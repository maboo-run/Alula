//! One owner for the SFTP stream. Dropping a connection also drops its reply
//! channel, so responses from the old host cannot reach the next browser.
use super::{Entry, Kind, Prompt, basename, join, parent, tree::Tree};
use alula_platform::{
    ssh::{session::Session, sftp::Client},
    tf,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

pub(super) const LIMIT: usize = 4 * 1024 * 1024;

// Two sessions may have read the same original. Prevent them from both
// passing the SFTP content check before either has installed its new file.
// Hold the mutex only while updating the set, never during network I/O.
#[derive(Clone, Eq, PartialEq, Hash)]
struct SaveTarget(String, String);

static SAVING: LazyLock<Mutex<HashSet<SaveTarget>>> = LazyLock::new(Default::default);
struct SaveGuard(SaveTarget);

impl SaveGuard {
    fn acquire(alias: String, path: &str) -> Result<Self> {
        let key = SaveTarget(alias, path.to_owned());
        ensure!(
            SAVING.lock().unwrap().insert(key.clone()),
            tf!(
                "另一个 SSH 标签正在保存该文件，请稍后重试。",
                "Another SSH tab is saving this file. Try again shortly."
            )
        );
        Ok(Self(key))
    }
}

impl Drop for SaveGuard {
    fn drop(&mut self) {
        SAVING.lock().unwrap().remove(&self.0);
    }
}

#[test]
fn concurrent_saves_only_exclude_the_same_host_and_path() {
    let lock = SaveGuard::acquire("test-a".into(), "/demo.txt").unwrap();
    assert!(SaveGuard::acquire("test-a".into(), "/demo.txt").is_err());
    assert!(SaveGuard::acquire("test-b".into(), "/demo.txt").is_ok());
    assert!(SaveGuard::acquire("test-a".into(), "/other").is_ok());
    drop(lock);
    assert!(SaveGuard::acquire("test-a".into(), "/demo.txt").is_ok());
}

pub(super) enum Request {
    List(String, Vec<String>),
    Expand(String),
    Open(String, bool),
    Save(String, String, Arc<[u8]>, Arc<[u8]>, Option<u64>),
    Create(String, bool),
    Rename(String, String),
    Remove(String, bool),
    Upload(String, Vec<PathBuf>),
    Download(String, PathBuf),
}

pub(super) enum Reply {
    Listing(String, Tree, usize, Option<String>),
    Branch(String, Vec<Entry>, usize),
    Opened(String, Vec<u8>, bool),
    Created(String),
    Saved(String, Arc<[u8]>, Option<u64>),
    Uploaded(String, usize, Vec<String>),
    Changed(String),
    Downloaded,
    Failed(String),
    Closed(String),
}

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    bytes: AtomicU64,
    session: Mutex<Option<Arc<Session>>>,
}

pub(super) struct Connection {
    tx: Sender<Request>,
    pub(super) rx: Receiver<Reply>,
    pub(super) prompts: Receiver<Prompt>,
    #[cfg(all(test, unix))]
    pub(super) test_terminal: Option<PathBuf>,
    control: Arc<Control>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.control.cancelled.store(true, Ordering::Release);
        if let Ok(lock) = self.control.session.lock()
            && let Some(session) = &*lock
        {
            session.terminate();
        }
    }
}

impl Connection {
    pub(super) fn start(alias: String) -> Self {
        Self::launch(move |prompts, control, commands, replies| {
            let (session, reader, writer) = Session::spawn(&alias, prompts)?;
            let session = Arc::new(session);
            *control.session.lock().unwrap() = Some(session.clone());
            if control.cancelled.load(Ordering::Acquire) {
                return Ok(());
            }
            let result = Client::new(reader, writer).and_then(|mut client| {
                let home = client.home()?;
                run(&mut client, home, control, commands, replies, || {
                    session.exited()
                })
            });
            if result.is_err() {
                // Wait for the final diagnostic from ssh's stderr drain.
                for _ in 0..8 {
                    if session.exited() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                if let Some(e) = session.error().filter(|e| !e.trim().is_empty()) {
                    anyhow::bail!("{e}");
                }
            }
            result
        })
    }

    fn launch(
        f: impl FnOnce(Sender<Prompt>, &Control, Receiver<Request>, &Sender<Reply>) -> Result<()>
        + Send
        + 'static,
    ) -> Self {
        let (tx, commands) = mpsc::channel();
        let (replies, rx) = mpsc::channel();
        let (ask, prompts) = mpsc::channel();
        let control = Arc::new(Control::default());
        let worker = control.clone();
        std::thread::spawn(move || {
            if let Err(e) = f(ask, &worker, commands, &replies) {
                let _ = replies.send(Reply::Closed(format!("{e:#}")));
            }
        });
        Self {
            tx,
            rx,
            prompts,
            #[cfg(all(test, unix))]
            test_terminal: None,
            control,
        }
    }

    pub(super) fn spawn_terminal(
        &self,
        rows: u16,
        cols: u16,
    ) -> Result<alula_platform::TerminalSession> {
        #[cfg(all(test, unix))]
        if let Some(script) = &self.test_terminal {
            return alula_platform::TerminalSession::spawn_with_shell(
                script.parent().unwrap(),
                script,
                rows,
                cols,
            );
        }
        let session = self
            .control
            .session
            .lock()
            .unwrap()
            .clone()
            .context(tf!("SSH 连接已关闭", "SSH connection closed"))?;
        session.spawn_terminal(rows, cols)
    }

    pub(super) fn send(&self, request: Request) -> bool {
        self.control.bytes.store(0, Ordering::Relaxed);
        self.tx.send(request).is_ok()
    }

    pub(super) fn bytes(&self) -> u64 {
        self.control.bytes.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn local(server: PathBuf, root: String) -> Self {
        Self::launch(move |_, control, commands, replies| {
            use std::process::{Command, Stdio};
            let mut process = Command::new(server)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let mut client = Client::new(
                process.stdout.take().unwrap(),
                process.stdin.take().unwrap(),
            )?;
            let result = run(&mut client, root, control, commands, replies, || false);
            drop(client);
            let _ = process.wait();
            result
        })
    }
}

fn run<R: Read, W: Write>(
    client: &mut Client<R, W>,
    home: String,
    control: &Control,
    commands: Receiver<Request>,
    replies: &Sender<Reply>,
    exited: impl Fn() -> bool,
) -> Result<()> {
    let listing = list_tree(client, home, Vec::new(), control)?;
    if replies.send(listing).is_err() {
        return Ok(());
    }
    while !control.cancelled.load(Ordering::Acquire) {
        let req = match commands.recv_timeout(Duration::from_secs(1)) {
            Ok(cmd) => cmd,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                ensure!(!exited(), tf!("SSH 连接已关闭", "SSH connection closed"));
                continue;
            }
        };
        let result = perform(client, req, control);
        if !client.connected() {
            result?;
            anyhow::bail!(tf!("SSH 连接已关闭", "SSH connection closed"));
        }
        let reply = result.unwrap_or_else(|e| Reply::Failed(format!("{e:#}")));
        if replies.send(reply).is_err() {
            break;
        }
    }
    Ok(())
}

// Refresh only the previously expanded branches, in parent-before-child order.
// Swap the result into the UI in one frame. A removed/replaced ancestor must
// never redirect a refresh through a newly introduced symbolic link.
fn list_tree<R: Read, W: Write>(
    client: &mut Client<R, W>,
    root: String,
    expanded: Vec<String>,
    control: &Control,
) -> Result<Reply> {
    let mut tree = Tree::root(&root, client.list(&root)?);
    let mut skipped = client.skipped_entries();
    let mut error = None;
    for dir in expanded {
        if control.cancelled.load(Ordering::Acquire) {
            break;
        }
        if tree.child(&dir).is_none_or(|e| e.kind != Kind::Directory) {
            continue;
        }
        match client.list(&dir) {
            Ok(entries) => {
                skipped += client.skipped_entries();
                tree.expand(dir, entries);
            }
            Err(e) if client.connected() => {
                error.get_or_insert_with(|| format!("{dir} · {e:#}"));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Reply::Listing(root, tree, skipped, error))
}

fn perform<R: Read, W: Write>(
    client: &mut Client<R, W>,
    request: Request,
    c: &Control,
) -> Result<Reply> {
    match request {
        Request::List(path, expanded) => list_tree(client, path, expanded, c),
        Request::Expand(path) => Ok(Reply::Branch(
            path.clone(),
            client.list(&path)?,
            client.skipped_entries(),
        )),
        Request::Open(path, link) => {
            if link && let Ok(entries) = client.list(&path) {
                return Ok(Reply::Branch(path, entries, client.skipped_entries()));
            }
            let data = client.read(&path, LIMIT)?;
            Ok(Reply::Opened(path, data, link))
        }
        Request::Save(alias, path, original, data, lock_revision) => {
            let _guard = SaveGuard::acquire(alias, &path)?;
            client.save(&path, &original, &data)?;
            Ok(Reply::Saved(path, data, lock_revision))
        }
        Request::Create(path, true) => {
            client.mkdir(&path)?;
            Ok(Reply::Changed(parent(&path).to_owned()))
        }
        Request::Create(path, false) => {
            client.create(&path, b"")?;
            Ok(Reply::Created(path))
        }
        Request::Rename(path, to) => {
            client.rename(&path, &to)?;
            Ok(Reply::Changed(parent(&path).to_owned()))
        }
        Request::Remove(path, dir) => {
            if dir {
                client.rmdir(&path)?
            } else {
                client.remove_file(&path)?
            }
            Ok(Reply::Changed(parent(&path).to_owned()))
        }
        Request::Upload(dir, paths) => {
            let mut done = 0;
            let mut errors = vec![];
            for local in paths {
                let mut upload = || -> Result<()> {
                    let name = local
                        .file_name()
                        .and_then(|s| s.to_str())
                        .context("Invalid filename")?;
                    let path = join(&dir, name)?;
                    ensure!(
                        local.symlink_metadata()?.is_file(),
                        tf!("仅支持上传普通文件", "Only regular files can be uploaded")
                    );
                    let f = UploadSource::new(File::open(&local)?)?;
                    client.upload(&path, &mut Meter(f, &c.bytes))
                };
                match upload() {
                    Ok(()) => done += 1,
                    Err(e) => errors.push(format!(
                        "{} · {e:#}",
                        local.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
                if !client.connected() || c.cancelled.load(Ordering::Acquire) {
                    break;
                }
            }
            Ok(Reply::Uploaded(dir, done, errors))
        }
        Request::Download(path, to) => {
            safe_local_file(&to, |out| client.download(&path, &mut Meter(out, &c.bytes)))
                .with_context(|| basename(&path).to_owned())?;
            Ok(Reply::Downloaded)
        }
    }
}

/// A cancelled or failed download must not leave a partial file or replace a
/// file created after the save panel was dismissed.
pub(super) fn safe_local_file(
    to: &Path,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(to.parent().context("Invalid path")?)?;
    write(f.as_file_mut())?;
    f.as_file().sync_all()?;
    f.persist_noclobber(to).map_err(|e| e.error).context(tf!(
        "未覆盖本地文件，请选择新的文件名",
        "No local file was overwritten. Choose a new name"
    ))?;
    Ok(())
}

struct Meter<'a, T>(T, &'a AtomicU64);
impl<T: Read> Read for Meter<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}
impl<T: Write> Write for Meter<'_, T> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(buf)?;
        self.1.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

// Signal an interrupted local read before the worker publishes the temporary
// upload under its final name, even if the source was truncated to zero bytes.
struct UploadSource {
    file: File,
    initial: std::fs::Metadata,
    offset: u64,
}

impl UploadSource {
    fn new(file: File) -> Result<Self> {
        let initial = file.metadata()?;
        ensure!(
            initial.is_file(),
            tf!("仅支持上传普通文件", "Only regular files can be uploaded")
        );
        Ok(Self {
            file,
            initial,
            offset: 0,
        })
    }
}

impl Read for UploadSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        self.offset += n as u64;
        if n == 0 || self.offset > self.initial.len() {
            let now = self.file.metadata()?;
            if self.offset != self.initial.len()
                || now.len() != self.offset
                || now.modified().ok() != self.initial.modified().ok()
            {
                return Err(std::io::Error::other(tf!(
                    "上传期间本地文件已改变",
                    "The local file changed during upload"
                )));
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
#[test]
fn truncated_source_aborts_upload() {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"not empty").unwrap();
    let mut input = UploadSource::new(file).unwrap();
    input.file.set_len(0).unwrap();
    assert!(input.read(&mut [0; 8]).is_err());
}
