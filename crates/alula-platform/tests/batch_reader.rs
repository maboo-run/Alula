use alula_platform::fs::BatchReader;
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

#[test]
fn batch_reads_only_regular_files_below_the_selected_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main"), "你好").unwrap();
    fs::write(root.join("src/other"), "other").unwrap();
    fs::write(root.join("root"), "root").unwrap();
    fs::write(tmp.path().join("outside"), "outside").unwrap();
    let mut reader = BatchReader::new(&root);
    let path = Path::new("src/main");
    let (mut file, stamp) = reader.open(path).unwrap();
    assert_eq!(stamp.size(), 6);
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "你好");
    for other in ["src/other", "root"] {
        let _ = reader.open(Path::new(other)).unwrap();
        assert!(!reader.unchanged(Path::new(other), &stamp));
        assert_eq!(
            reader.unchanged(path, &stamp),
            cfg!(any(target_os = "macos", target_os = "linux"))
        );
    }
    for invalid in [
        "",
        "src",
        "src/main/",
        "src/../root",
        "../outside",
        "missing",
    ] {
        let invalid = Path::new(invalid);
        assert!(reader.open(invalid).is_err());
        assert!(!reader.unchanged(invalid, &stamp));
    }
    let absolute = root.join(path);
    assert!(reader.open(&absolute).is_err());
    assert!(!reader.unchanged(&absolute, &stamp));
}

#[test]
fn same_length_write_and_replacement_with_original_mtime_invalidate_the_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let path = Path::new("source");
    let full = tmp.path().join(path);
    let modified = UNIX_EPOCH + Duration::new(1_700_000_000, 123_000_000);
    let write = |to: &Path, text| {
        fs::write(to, text).unwrap();
        File::options()
            .write(true)
            .open(to)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };
    write(&full, "one");
    let mut reader = BatchReader::new(tmp.path());
    let (_, first) = reader.open(path).unwrap();
    // Preserve size and mtime so only the inode change time distinguishes this edit.
    std::thread::sleep(Duration::from_millis(10));
    write(&full, "two");
    assert!(!reader.unchanged(path, &first));
    let (_, second) = reader.open(path).unwrap();
    let other = tmp.path().join("replacement");
    write(&other, "new");
    fs::rename(other, &full).unwrap();
    assert!(!reader.unchanged(path, &second));
    let (_, third) = reader.open(path).unwrap();
    fs::remove_file(full).unwrap();
    assert!(!reader.unchanged(path, &third));
}

#[cfg(unix)]
#[test]
fn links_cannot_replace_a_file_or_a_parent_during_a_batch() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    let path = Path::new("src/main");
    fs::write(root.join(path), "original").unwrap();
    let mut reader = BatchReader::new(root);
    let (_, stamp) = reader.open(path).unwrap();
    fs::rename(root.join(path), root.join("src/moved")).unwrap();
    symlink("moved", root.join(path)).unwrap();
    assert!(!reader.unchanged(path, &stamp));
    assert!(reader.open(path).is_err());
    symlink("src", root.join("alias")).unwrap();
    let alias = Path::new("alias/moved");
    let (_, moved) = reader.open(Path::new("src/moved")).unwrap();
    assert!(!reader.unchanged(path, &moved));
    assert!(!reader.unchanged(alias, &moved));
    assert!(reader.open(alias).is_err());
}

#[test]
fn batch_can_backtrack_from_deep_paths_and_switch_between_similarly_named_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let deep = Path::new("a/api").join("dir/".repeat(32));
    let paths = [
        deep.join("one/main"),
        deep.join("two/main"),
        Path::new("a/api/main").to_owned(),
        Path::new("a/api2/main").to_owned(),
        Path::new("main").to_owned(),
    ];
    for (i, path) in paths.iter().enumerate() {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), [i as u8]).unwrap();
    }
    let mut reader = BatchReader::new(root);
    for i in [0, 1, 2, 3, 4, 3, 2, 1, 0] {
        let (mut file, _) = reader.open(&paths[i]).unwrap();
        let mut byte = [0];
        file.read_exact(&mut byte).unwrap();
        assert_eq!(byte, [i as u8]);
    }
}

#[cfg(unix)]
#[test]
fn a_batch_keeps_using_the_checked_common_ancestor_across_sibling_directories() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = Path::new("repos").join("nested/".repeat(20));
    let base = root.join(&prefix);
    for dir in ["project/src", "project/src2", "outside/src2"] {
        fs::create_dir_all(base.join(dir)).unwrap();
        fs::write(base.join(dir).join("file"), dir).unwrap();
    }
    let mut reader = BatchReader::new(root);
    let _ = reader.open(&prefix.join("project/src/file")).unwrap();
    fs::rename(base.join("project"), base.join("moved")).unwrap();
    symlink("outside", base.join("project")).unwrap();
    symlink("../outside/src2", base.join("moved/link")).unwrap();
    assert!(reader.open(&prefix.join("project/link/file")).is_err());
    let sibling = prefix.join("project/src2/file");
    let (mut file, stamp) = reader.open(&sibling).unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "project/src2");
    let mut fresh = BatchReader::new(root);
    assert!(!fresh.unchanged(&sibling, &stamp));
    assert!(fresh.open(&sibling).is_err());
}
