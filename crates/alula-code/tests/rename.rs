use alula_code::{
    create_project_file_with_bytes, create_project_folder, read_file_bytes, rename_project_file,
};
use std::{fs, path::Path};

#[test]
fn rename_project_file_is_exclusive_and_local() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("notes")).unwrap();
    let old = Path::new("notes/草稿.md");
    fs::write(root.join(old), "original").unwrap();
    fs::write(root.join("notes/taken.md"), "other").unwrap();
    let rename = |new: &str| rename_project_file(root, old, Path::new(new));
    for bad in [
        "notes/taken.md",
        "notes/.Git",
        "notes/../outside",
        "other",
        "notes/file/",
        "notes/file/.",
    ] {
        assert!(rename(bad).is_err(), "{bad}");
        assert!(root.join(old).exists());
    }
    assert_eq!(
        fs::read_to_string(root.join("notes/taken.md")).unwrap(),
        "other"
    );
    rename("notes/草稿.md").unwrap();
    rename("notes/.hidden").unwrap();
    assert!(!root.join(old).exists());
    assert_eq!(
        fs::read_to_string(root.join("notes/.hidden")).unwrap(),
        "original"
    );
}

#[test]
fn relative_file_operations_require_a_leaf_and_preserve_existing_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    create_project_folder(root, Path::new("文档")).unwrap();
    let name = Path::new("文档/草稿.md");
    create_project_file_with_bytes(root, name, b"first").unwrap();
    assert!(create_project_file_with_bytes(root, name, b"second").is_err());
    assert!(create_project_folder(root, name).is_err());
    assert_eq!(read_file_bytes(root, name, 5).unwrap(), b"first");
    assert!(read_file_bytes(root, name, 4).is_err());
    for path in ["文档/草稿.md/", "文档/草稿.md/.", "文档/../文档/草稿.md"] {
        assert!(read_file_bytes(root, Path::new(path), 5).is_err(), "{path}");
    }
    for path in ["文档/new/.", "文档/new/", "文档/../new", ".git/new"] {
        assert!(
            create_project_folder(root, Path::new(path)).is_err(),
            "{path}"
        );
        assert!(
            create_project_file_with_bytes(root, Path::new(path), b"").is_err(),
            "{path}"
        );
    }
    assert!(!root.join("文档/new").exists());
    assert_eq!(fs::read(root.join(name)).unwrap(), b"first");
}

#[test]
fn racing_renames_never_replace_a_winner() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let gate = std::sync::Barrier::new(2);
    for name in ["a", "b"] {
        fs::write(root.join(name), name).unwrap();
    }
    let move_one = |name: &str| {
        gate.wait();
        rename_project_file(root, Path::new(name), Path::new("winner")).is_ok()
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(|| move_one("a"));
        let second = move_one("b");
        assert_ne!(first.join().unwrap(), second);
        let (winner, loser) = if second { ("b", "a") } else { ("a", "b") };
        assert_eq!(fs::read_to_string(root.join("winner")).unwrap(), winner);
        assert_eq!(fs::read_to_string(root.join(loser)).unwrap(), loser);
    });
}

#[cfg(windows)]
#[test]
fn windows_names_accept_native_separators_but_not_device_paths_or_streams() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    create_project_folder(root, Path::new("notes")).unwrap();
    let old = Path::new(r"notes\草稿.md");
    create_project_file_with_bytes(root, old, b"content").unwrap();
    for path in [
        r"notes\草稿.md:stream",
        r"notes\NUL.txt",
        r"notes\CON",
        r"notes\COM1",
        r"notes\invalid.",
        r"notes\trailing ",
        r"notes\new\",
        r"C:\new",
    ] {
        let path = Path::new(path);
        assert!(rename_project_file(root, old, path).is_err(), "{path:?}");
        assert!(
            create_project_file_with_bytes(root, path, b"").is_err(),
            "{path:?}"
        );
        assert!(create_project_folder(root, path).is_err(), "{path:?}");
    }
    rename_project_file(root, old, Path::new("notes/新文件.md")).unwrap();
    assert_eq!(fs::read(root.join("notes/新文件.md")).unwrap(), b"content");
}

#[cfg(unix)]
#[test]
fn rename_rejects_directories_and_symlinks() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("dir")).unwrap();
    fs::write(root.join("dir/a"), "content").unwrap();
    symlink("dir", root.join("link")).unwrap();
    symlink("dir/a", root.join("alias")).unwrap();
    for old in ["dir", "alias", "link/a"] {
        let old = Path::new(old);
        assert!(rename_project_file(root, old, &old.with_file_name("new")).is_err());
    }
    for path in ["link/a", "alias"] {
        assert!(read_file_bytes(root, Path::new(path), 128).is_err());
    }
    assert!(create_project_file_with_bytes(root, Path::new("link/b"), b"x").is_err());
    assert!(create_project_folder(root, Path::new("link/dir")).is_err());
    symlink("a", root.join("dir/alias")).unwrap();
    assert!(rename_project_file(root, Path::new("dir/a"), Path::new("dir/alias")).is_err());
    assert!(root.join("dir/alias").is_symlink());
    assert!(root.join("dir/a").is_file());
}
