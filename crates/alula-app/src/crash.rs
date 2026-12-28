//! Only the panic path resolves the data directory or opens a file.
use std::{
    fs::{OpenOptions, create_dir_all},
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) fn install() {
    install_with(|| {
        let home = std::env::home_dir()?;
        Some(if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Alula")
        } else {
            home.join(".local/share/Alula")
        })
    });
}

fn install_with(directory: impl Fn() -> Option<PathBuf> + Send + Sync + 'static) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if let Some(dir) = directory() {
            let _ = append(&dir, info);
        }
        previous(info);
    }));
}

fn append(dir: &Path, info: &panic::PanicHookInfo<'_>) -> io::Result<()> {
    create_dir_all(dir)?;
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut log = options.open(dir.join("crash.log"))?;
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let time = chrono::DateTime::from_timestamp(seconds as i64, 0).unwrap_or_default();
    let message = info.payload_as_str().unwrap_or("non-string panic");
    let message = &message[..message.floor_char_boundary(1024)];
    let (file, line, col) = info
        .location()
        .map_or(("?", 0, 0), |p| (p.file(), p.line(), p.column()));
    let record = format!(
        "{time} Alula {} {file}:{line}:{col} {message:?}\n",
        env!("CARGO_PKG_VERSION")
    );
    log.write_all(record.as_bytes())
}

#[test]
fn crash_hook_isolated() {
    // A child test process keeps the global hook out of concurrent GPUI tests.
    const KEY: &str = "ALULA_CRASH_TEST_DIR";
    if let Some(path) = std::env::var_os(KEY) {
        let dir = PathBuf::from(path);
        install_with(move || Some(dir.clone()));
        for _ in 0..2 {
            assert!(panic::catch_unwind(|| panic!("错误🙂\n第二行")).is_err());
        }
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");
    let run = || {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash::crash_hook_isolated"])
            .env(KEY, &dir)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result);
    };
    run();
    let log = std::fs::read_to_string(dir.join("crash.log")).unwrap();
    assert_eq!(log.lines().count(), 2);
    assert!(
        log.lines()
            .all(|line| line.contains(env!("CARGO_PKG_VERSION"))
                && line.contains("crash.rs:")
                && line.contains("错误🙂\\n第二行")
                && line.contains("UTC"))
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "blocked").unwrap();
    run();
}
