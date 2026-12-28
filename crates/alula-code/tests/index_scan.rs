use alula_code::{SearchOptions, SymbolIndex};
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

#[test]
fn incomplete_inventory_retains_unvisited_paths_but_not_invalidated_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let db = dir.path().join("index.sqlite");
    let mut writer = SymbolIndex::open(&db).unwrap();
    let options = SearchOptions::default();
    let cancel = AtomicBool::new(false);
    fs::write(root.join("a.md"), "# Notes").unwrap();
    fs::write(root.join("b.rs"), "fn first() {}").unwrap();
    fs::write(root.join("c.rs"), "fn last() {}").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("b.rs", root.join("0.rs")).unwrap();
    let status = || {
        Command::new("git")
            .current_dir(&root)
            .args(["status", "--porcelain"])
            .output()
            .unwrap()
            .stdout
    };
    let before = status();
    let find = |name| {
        SymbolIndex::open_snapshot(&db, &root)
            .unwrap()
            .find(name, None, 10)
            .unwrap()
    };
    assert_eq!(writer.refresh(&root, &options, &cancel).unwrap().indexed, 2);
    assert_eq!(find("first")[0].path, Path::new("b.rs"));

    fs::write(root.join("b.rs"), b"binary\0").unwrap();
    fs::write(root.join("c.rs"), "fn changed() {}").unwrap();
    for (limit, removed) in [(1, 0), (2, 1)] {
        let partial = SearchOptions {
            max_files: limit,
            ..Default::default()
        };
        let result = writer.refresh(&root, &partial, &cancel).unwrap();
        assert_eq!((result.indexed, result.removed), (0, removed));
        assert_eq!(find("first").len(), 1 - removed);
        assert_eq!(find("last")[0].path, Path::new("c.rs"));
        assert!(find("changed").is_empty());
    }
    assert_eq!(writer.refresh(&root, &options, &cancel).unwrap().indexed, 1);
    assert!(find("last").is_empty());
    assert_eq!(find("changed")[0].path, Path::new("c.rs"));
    assert_eq!(status(), before);
}
