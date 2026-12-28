//! A single pending snapshot replaces older typing, even during cold initialization.
use super::*;
use gpui_component::input::Rope;
use std::sync::Mutex;

struct Job {
    revision: u64,
    text: Rope,
    at: usize,
    request: Request,
    cancel: Arc<AtomicBool>,
}
#[derive(Default)]
struct Pending {
    save: Option<String>,
    next: Option<Job>,
}
pub(super) struct Answer {
    pub revision: u64,
    pub result: anyhow::Result<Reply>,
    pub cancel: Arc<AtomicBool>,
    pub request: Request,
}
pub(super) struct Worker {
    pending: Arc<Mutex<Pending>>,
    wake: mpsc::SyncSender<()>,
    closed: Arc<AtomicBool>,
    pub answers: Receiver<Answer>,
    cancel: Arc<AtomicBool>,
    pub pending_hint: bool,
    pub format: bool,
}

impl Worker {
    pub fn start(
        s: &Workspace,
        server: Arc<lsp::Client>,
        source: navigation::SourceId,
        reader: &InputState,
    ) -> Self {
        let (wake, rx) = mpsc::sync_channel(1);
        let (tx, answers) = mpsc::sync_channel(1);
        let ready = s.diff_ready.clone();
        let queue = Arc::new(Mutex::new(Pending::default()));
        let closed = Arc::new(AtomicBool::new(false));
        let editor = Editor::new(
            server,
            source,
            s.go_overrides(),
            s.settings.sdk_roots.clone(),
            closed.clone(),
        );
        let pending = queue.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let initial_cancel = cancel.clone();
        let revision = reader.code_revision();
        let initial = reader.text().clone();
        std::thread::spawn(move || {
            let run = |job: Job| {
                let result =
                    editor.request(&job.text.to_string(), job.at, job.request, &job.cancel);
                if (job.request == Request::Sync || !job.cancel.load(Ordering::Relaxed))
                    && tx
                        .send(Answer {
                            revision: job.revision,
                            result,
                            cancel: job.cancel,
                            request: job.request,
                        })
                        .is_ok()
                {
                    let _ = ready.try_send(());
                }
            };
            run(Job {
                revision,
                text: initial,
                at: 0,
                request: Request::Sync,
                cancel: initial_cancel,
            });
            while rx.recv().is_ok() {
                let Pending { save, next } = std::mem::take(&mut *pending.lock().unwrap());
                if let Some(saved) = save {
                    let _ = editor.request(&saved, 0, Request::Save, &AtomicBool::new(false));
                }
                if let Some(job) = next {
                    run(job)
                }
            }
        });
        Self {
            pending: queue,
            wake,
            answers,
            closed,
            cancel,
            pending_hint: false,
            format: false,
        }
    }
    pub fn supersede(&mut self) {
        self.pending_hint = false;
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn submit(&mut self, reader: &InputState, request: Request) {
        self.supersede();
        self.cancel = Arc::new(AtomicBool::new(false));
        self.pending.lock().unwrap().next = Some(Job {
            revision: reader.code_revision(),
            text: reader.text().clone(),
            at: reader.cursor(),
            request,
            cancel: self.cancel.clone(),
        });
        let _ = self.wake.try_send(());
    }
    pub fn save(&self, text: &str) {
        self.pending.lock().unwrap().save = Some(text.into());
        let _ = self.wake.try_send(());
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.supersede();
        self.closed.store(true, Ordering::Relaxed);
    }
}
