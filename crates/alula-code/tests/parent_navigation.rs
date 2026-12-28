use alula_code::navigation::*;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

fn in_parent(entries: &[(&str, &str)], check: impl FnOnce(&Path, &[PathBuf])) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let git = |repo: &str, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(root.join(repo))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };
    for repo in ["a", "z"] {
        fs::create_dir(root.join(repo)).unwrap();
        git(repo, &["init", "-q"]);
    }
    // The inventory alone is sufficient for unrelated files. No provider
    // should open them, even when they fill the entire cold scan budget.
    let mut files: Vec<PathBuf> = (0..8192).map(|i| format!("a/{i:04}.txt").into()).collect();
    for (file, text) in entries {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::write(root.join(file), text).unwrap();
        files.push(file.into());
    }
    files.sort();
    let status = || ["a", "z"].map(|repo| git(repo, &["status", "--porcelain"]));
    let before = status();
    check(root, &files);
    assert_eq!(status(), before);
}

fn lookup(root: &Path, files: &[PathBuf], file: &str) -> Resolution {
    let source = SourceId::project(root, Path::new(file)).unwrap();
    let text = source.read(8192).unwrap();
    resolve_with_files(
        None,
        Query {
            source: &source,
            text: &text,
            offset: text.find("record").unwrap(),
            intent: Intent::Smart,
            cancel: &AtomicBool::new(false),
        },
        files,
    )
    .unwrap()
}

#[test]
fn cold_navigation_counts_only_compatible_files_and_keeps_sibling_hits() {
    let client = "int main(void) { return record(); }";
    let body = "int record(void) { return 0; }";
    in_parent(
        &[
            ("a/other.c", body),
            ("z/client.c", client),
            ("z/lib.c", body),
        ],
        |root, files| {
            let defs = lookup(root, files, "z/client.c");
            assert_eq!(defs.targets.len(), 2, "{defs:?}");
            assert!(!defs.truncated);
            for (target, file) in defs.targets.iter().zip(["z/lib.c", "a/other.c"]) {
                assert_eq!(target.source.git_path(), Some(Path::new(file)));
                assert_eq!(target.position.offset(body), body.find("record"));
                assert!(target.verify(body));
            }
            let refs = lookup(root, files, "z/lib.c");
            assert_eq!(refs.targets.len(), 1, "{refs:?}");
            assert!(!refs.truncated);
            let target = &refs.targets[0];
            assert_eq!(target.source.path(), Path::new("z/client.c"));
            assert_eq!(target.position.offset(client), client.find("record"));
            assert!(target.verify(client));
        },
    );
}

#[test]
fn cold_navigation_prefers_local_calls_before_the_hit_limit() {
    let noise = format!("void f(void) {{ {} }}", "record();".repeat(500));
    in_parent(
        &[
            ("a/calls.c", &noise),
            ("z/client.c", "void main(void) { record(); }"),
            ("z/jobs/task.c", "void run(void) { record(); }"),
            ("z/lib.c", "void record(void) {}"),
        ],
        |root, files| {
            let refs = lookup(root, files, "z/lib.c");
            assert!(refs.truncated);
            assert_eq!(refs.targets.len(), 500);
            assert_eq!(refs.targets[0].source.path(), Path::new("z/client.c"));
            assert_eq!(refs.targets[1].source.path(), Path::new("z/jobs/task.c"));
        },
    );
}

#[test]
fn cold_php_method_lookup_skips_unrelated_files() {
    let body = "<?php namespace Shop; class Store { public static function record() {} }";
    in_parent(
        &[
            ("z/client.php", r"<?php use Shop\Store; Store::record();"),
            ("z/lib/Store.php", body),
        ],
        |root, files| {
            let defs = lookup(root, files, "z/client.php");
            assert_eq!(defs.targets.len(), 1, "{defs:?}");
            assert!(!defs.truncated);
            let target = &defs.targets[0];
            assert_eq!(target.source.path(), Path::new("z/lib/Store.php"));
            assert_eq!(target.position.offset(body), body.find("record"));
            assert!(target.verify(body));
        },
    );
}

#[test]
fn cold_go_markers_find_an_interface_in_a_sibling_package() {
    let body = "package disk\ntype Store struct{}\nfunc (s *Store) Record() {}\n";
    in_parent(
        &[
            ("z/go.mod", "module example.org/app\ngo 1.22\n"),
            (
                "z/api/api.go",
                "package api\ntype Sink interface { Record() }",
            ),
            ("z/disk/body.go", body),
        ],
        |root, files| {
            let source = SourceId::project(root, Path::new("z/disk/body.go")).unwrap();
            let markers = go_markers(
                None,
                &source,
                body,
                files,
                Default::default(),
                8,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(markers.len(), 1, "{markers:?}");
            assert_eq!(markers[&2].hint, "实现 Sink.Record");
            assert_eq!(markers[&2].position.offset(body), body.find("Record"));
        },
    );
}
