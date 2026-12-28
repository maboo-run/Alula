use std::{
    io::Read,
    process::{Command, Stdio},
};

#[test]
fn worker_publishes_complete_indexes_and_stops_on_disconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = tempfile::tempdir().unwrap();
    let db = store.path().join("test.sqlite");
    assert!(
        Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("demo.rs"), "fn first() {}\n").unwrap();
    let spawn = || {
        Command::new(env!("CARGO_BIN_EXE_alula-index"))
            .arg(&root)
            .arg(&db)
            .arg("git")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    for expected in ["1", "0"] {
        let mut child = spawn();
        let mut counts = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut counts)
            .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(counts.trim(), expected);
    }
    for i in 0..500 {
        std::fs::write(root.join(format!("file{i}.rs")), "fn second() {}\n").unwrap();
    }
    let mut child = spawn();
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success());
    let index = alula_code::SymbolIndex::open_snapshot(&db, &root).unwrap();
    assert_eq!(index.find("first", None, 1).unwrap().len(), 1);
    assert!(index.find("second", None, 1).unwrap().is_empty());
}

#[test]
fn index_worker_respects_file_limit_changes_in_both_directions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = tempfile::tempdir().unwrap();
    let db = store.path().join("symbols.sqlite");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        root.join("generated.go"),
        format!(
            "package demo\n//{}\nfunc Large() {{}}\n",
            "z".repeat(2 * 1024 * 1024)
        ),
    )
    .unwrap();
    for (limit, expected) in [(None, 1), (Some("2"), 0), (Some("4"), 1)] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_alula-index"))
            .arg(&root)
            .arg(&db)
            .arg("git")
            .args(limit)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let _keep_alive = child.stdin.take();
        assert!(child.wait().unwrap().success());
        let index = alula_code::SymbolIndex::open_snapshot(&db, &root).unwrap();
        assert_eq!(index.find("Large", None, 1).unwrap().len(), expected);
    }
}
