//! Watch the private process group, including compiler and tsserver children.
//! The sampler owns a shared group handle until it has stopped.
use super::*;
use alula_platform::tf;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const LIMIT_MIB: u64 = 2048;
const MIB: u64 = 1024 * 1024;

pub(super) struct Watch {
    limit_mib: u64,
    peak: Arc<AtomicU64>,
    stop: mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    pub(super) fn message(&self) -> String {
        tf!(
            "语言服务器进程组内存超过 {} MiB，已释放",
            "Language server group exceeded {} MiB and was stopped",
            self.limit_mib
        )
    }
    pub(super) fn start(group: Arc<ProcessGroup>, limit_mib: u64) -> Self {
        let peak = Arc::new(AtomicU64::new(0));
        let sample = peak.clone();
        let (stop, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            loop {
                let bytes = group.memory_bytes();
                let previous = sample.fetch_max(bytes, Ordering::Relaxed);
                if previous.max(bytes) > limit_mib * MIB {
                    group.terminate();
                    break;
                }
                if !matches!(
                    rx.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        });
        Self {
            limit_mib,
            peak,
            stop,
            worker: Some(worker),
        }
    }

    pub(super) fn observe(&self, group: &ProcessGroup) -> u64 {
        let bytes = group.memory_bytes();
        self.peak.fetch_max(bytes, Ordering::Relaxed).max(bytes)
    }

    pub(super) fn exceeded(&self) -> bool {
        self.peak.load(Ordering::Relaxed) > self.limit_mib * MIB
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    #[test]
    fn private_group_reclaims_a_helper_then_falls_back_and_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("repo");
        std::fs::create_dir(&project).unwrap();
        let script = root.join("server.py");
        std::fs::write(&script, r#"import sys,json,subprocess,pathlib,time
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    m=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in m: continue
    if m['method']=='initialize':
        result={'capabilities':{}}
    else:
        if not pathlib.Path('started').exists():
            pathlib.Path('started').touch()
            subprocess.run([sys.executable,'-c','import time; a=b"x"*96000000; time.sleep(7)'])
        result=[dict(uri=m['params']['textDocument']['uri'],range={'start':{'line':0,'character':4}})]
    data=json.dumps(dict(id=m['id'],jsonrpc='2.0',result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
        let text = "int hit(void) { return 1; }\nint main(void) { return hit(); }";
        let src = SourceId::project(&project, Path::new("main.c")).unwrap();
        std::fs::write(project.join(src.path()), text).unwrap();
        let mut client = Client::new(
            [("c".into(), format!("python3 '{}'", script.display()))].into(),
            4,
        );
        client.limit_mib = 64;
        let query = || {
            resolve_with_server(
                None,
                Query {
                    source: &src,
                    text,
                    offset: text.rfind("hit").unwrap(),
                    intent: Intent::Declaration,
                    cancel: &AtomicBool::new(false),
                },
                &[],
                Default::default(),
                Some(&client),
            )
            .unwrap()
        };
        let first = query();
        assert!(client.status().contains("64 MiB"), "{}", client.status());
        assert!(client.process_id().is_none());
        assert_ne!(first.targets[0].evidence, Evidence::LanguageServer);
        let second = query();
        assert_eq!(second.targets[0].evidence, Evidence::LanguageServer);
        assert_eq!(first.targets[0].position, second.targets[0].position);
        assert!(client.process_id().is_some());
    }
}
