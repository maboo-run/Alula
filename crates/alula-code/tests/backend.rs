use alula_code::*;
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

#[test]
fn aligns_changed_utf8_lines_and_preserves_line_endings() {
    let rows = diff("same\r\ncafé blue\r\nlast", "same\r\ncafé green\r\nlast\n");
    assert_eq!(change_rows(&rows), [1]);
    assert_eq!(rows[1].old.as_ref().unwrap().changed, vec![6..10]);
    assert_eq!(rows[1].new.as_ref().unwrap().changed, vec![6..11]);
    assert_eq!(rows[2].old.as_ref().unwrap().number, 3);
}

#[test]
fn resolves_diff3_with_crlf_and_rejects_truncated_conflicts() {
    let text = "first\r\n<<<<<<< HEAD\r\nour\r\n||||||| base\r\nold\r\n=======\r\ntheir\r\n>>>>>>> other\r\nlast";
    let blocks = conflicts(text).unwrap();
    assert_eq!(
        resolve_conflict(text, &blocks[0], ConflictChoice::Both).unwrap(),
        "first\r\nour\r\ntheir\r\nlast"
    );
    assert!(conflicts("<<<<<<< HEAD\nour\n").is_err());
}

#[test]
fn rejects_stale_saves_and_preserves_external_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("file");
    fs::write(&path, "external").unwrap();
    assert!(save_checked(&path, "old", "ours").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "external");
    save_checked(&path, "external", "resolved").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "resolved");
}

#[test]
fn checked_save_uses_the_same_file_identity_as_read_and_rename() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(root.join("src")).unwrap();
    let path = Path::new("src/示例.rs");
    fs::write(root.join(path), "old\r\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join(path), fs::Permissions::from_mode(0o750)).unwrap();
    }
    for alias in ["src/示例.rs/", "src/示例.rs/.", "src/../src/示例.rs"] {
        assert!(
            save_checked_in(&root, Path::new(alias), "old\r\n", "wrong").is_err(),
            "{alias}"
        );
    }
    save_checked_in(&root, path, "old\r\n", "new\r\n").unwrap();
    let git = alula_core::Repository::open(&root).unwrap();
    assert_eq!(read_file_bytes(&root, path, 32).unwrap(), b"new\r\n");
    assert_eq!(git.read_file(path).unwrap(), b"new\r\n");
    let changes = git.status().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, path);
    assert!(changes[0].untracked());
    assert_eq!(fs::read_dir(root.join("src")).unwrap().count(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(root.join(path)).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }
}

#[test]
fn searches_git_visible_files_with_a_result_limit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join(".gitignore"), "ignore.txt\n").unwrap();
    fs::write(root.join("ignore.txt"), "needle").unwrap();
    fs::write(root.join("visible.txt"), "Needle needle\nneedle").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("visible.txt"), root.join("link")).unwrap();
    let options = SearchOptions {
        max_results: 1,
        case_sensitive: false,
        ..Default::default()
    };
    let results = search(root, "needle", &options, &AtomicBool::new(false)).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].path, Path::new("visible.txt"));
    assert_eq!((results[0].line, results[0].column), (1, 1));
    assert!(
        list_files(root, 100)
            .unwrap()
            .iter()
            .all(|p| p != Path::new("link") && p != Path::new("ignore.txt"))
    );
}

#[test]
fn indexes_real_definitions_and_replaces_changed_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let source = root.join("main.rs");
    fs::write(&source, "fn run() {}\nfn main() { run(); }\n").unwrap();
    let db = dir.path().join("symbols.db");
    let mut index = SymbolIndex::open(&db).unwrap();
    let options = SearchOptions::default();
    let cancel = AtomicBool::new(false);
    assert_eq!(index.refresh(&root, &options, &cancel).unwrap().indexed, 1);
    assert_eq!(index.refresh(&root, &options, &cancel).unwrap().indexed, 0);
    assert_eq!(
        index
            .find("run", Some(SymbolKind::Definition), 10)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        index
            .find("run", Some(SymbolKind::Reference), 10)
            .unwrap()
            .len(),
        1
    );
    assert!(
        !highlight(Path::new("main.rs"), "fn run() {}")
            .unwrap()
            .is_empty()
    );
    fs::write(&source, "fn new() {}\n").unwrap();
    assert_eq!(index.refresh(&root, &options, &cancel).unwrap().indexed, 1);
    drop(index);
    let index = SymbolIndex::open(&db).unwrap();
    assert!(index.find("run", None, 10).unwrap().is_empty());
    assert_eq!(index.find("new", None, 10).unwrap().len(), 1);
}

#[test]
fn finds_symbols_and_highlights_in_each_supported_language() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    for (file, source) in [
        ("main.rs", "fn rust_func() {}"),
        ("main.go", "package main\nfunc go_func() {}"),
        ("main.py", "def py_func():\n    pass"),
        ("Main.java", "class Main { void java_func() {} }"),
        ("main.c", "void c_func(void) {}"),
        ("main.php", "<?php function php_func() {}"),
    ] {
        fs::write(root.join(file), source).unwrap();
        assert!(
            !highlight(Path::new(file), source).unwrap().is_empty(),
            "{file}"
        );
    }
    let mut index = SymbolIndex::open(&dir.path().join("symbols.db")).unwrap();
    let cancel = AtomicBool::new(false);
    let options = SearchOptions::default();
    assert_eq!(index.refresh(&root, &options, &cancel).unwrap().indexed, 6);
    for name in [
        "rust_func",
        "go_func",
        "py_func",
        "java_func",
        "c_func",
        "php_func",
    ] {
        assert_eq!(
            index
                .find(name, Some(SymbolKind::Definition), 1)
                .unwrap()
                .len(),
            1,
            "{name}"
        );
    }
    fs::remove_file(root.join("main.rs")).unwrap();
    let cancelled = AtomicBool::new(true);
    assert!(index.refresh(&root, &options, &cancelled).is_err());
    assert_eq!(index.find("rust_func", None, 1).unwrap().len(), 1);
    assert_eq!(index.refresh(&root, &options, &cancel).unwrap().removed, 1);
    assert!(index.find("rust_func", None, 1).unwrap().is_empty());
}

#[test]
fn indexes_constant_definitions_separately_from_uses() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    for (file, source) in [
        (
            "limits.go",
            "package limits\nconst ( GO_LIMIT, GO_MIN = 3, 1 )\nvar value = GO_LIMIT\n",
        ),
        (
            "Limits.java",
            "package example;\ninterface Limits { int JAVA_LIMIT = 3, JAVA_MIN = 1; }\nclass Use { int limit = Limits.JAVA_LIMIT; }\n",
        ),
        (
            "limits.phtml",
            "<?php\nclass Limits { public const PHP_LIMIT = 3, PHP_MIN = 1; }\n$value = Limits::PHP_LIMIT;\n",
        ),
    ] {
        fs::write(root.join(file), source).unwrap();
    }
    fs::write(
        root.join("Other.java"),
        "class Other { static final int JAVA_FIELD = 2; }\nenum Mode { JAVA_MODE }",
    )
    .unwrap();
    fs::write(root.join("global.php"), "<?php\nconst PHP_GLOBAL = 1;\nenum Mode { case PHP_MODE; }\n\\define('PHP_DEFINED', 10);\ndefine(\"PHP_DOUBLE_QUOTED\", 10);\ndefine('PHP_' . 'DYNAMIC', 10);").unwrap();
    let db = dir.path().join("symbols.db");
    let mut index = SymbolIndex::open(&db).unwrap();
    index
        .refresh(&root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    for name in ["GO_LIMIT", "JAVA_LIMIT", "PHP_LIMIT"] {
        let definitions = index.find(name, Some(SymbolKind::Definition), 10).unwrap();
        let references = index.find(name, Some(SymbolKind::Reference), 10).unwrap();
        assert_eq!(
            definitions.iter().map(|item| item.line).collect::<Vec<_>>(),
            [2],
            "{name} declaration"
        );
        assert_eq!(
            references.iter().map(|item| item.line).collect::<Vec<_>>(),
            [3],
            "{name} reference"
        );
        assert_eq!(
            index.search(name, None, 1).unwrap()[0].kind,
            SymbolKind::Definition
        );
    }
    for name in [
        "GO_MIN",
        "JAVA_MIN",
        "PHP_MIN",
        "JAVA_FIELD",
        "JAVA_MODE",
        "PHP_GLOBAL",
        "PHP_MODE",
        "PHP_DEFINED",
        "PHP_DOUBLE_QUOTED",
    ] {
        assert_eq!(
            index
                .find(name, Some(SymbolKind::Definition), 10)
                .unwrap()
                .len(),
            1,
            "{name}"
        );
        assert!(
            index
                .find(name, Some(SymbolKind::Reference), 10)
                .unwrap()
                .is_empty(),
            "{name}"
        );
    }
    assert!(
        index
            .find("PHP_", Some(SymbolKind::Definition), 10)
            .unwrap()
            .is_empty()
    );
    drop(index);
    let old_cache = rusqlite::Connection::open(&db).unwrap();
    old_cache
        .execute_batch("PRAGMA user_version=1; UPDATE symbol SET kind=1 WHERE name='GO_LIMIT';")
        .unwrap();
    drop(old_cache);
    let mut index = SymbolIndex::open(&db).unwrap();
    index
        .refresh(&root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(
        index
            .find("GO_LIMIT", Some(SymbolKind::Definition), 10)
            .unwrap()
            .len(),
        1,
        "old cache must reindex unchanged sources"
    );
}

#[test]
fn accepts_a_standalone_separator_outside_of_conflicts() {
    assert!(conflicts("Heading\n=======\nbody").unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn rejects_symlink_components_and_oversized_files() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("text"), "private").unwrap();
    fs::write(root.path().join("big"), "12345").unwrap();
    std::os::unix::fs::symlink(other.path(), root.path().join("link")).unwrap();
    assert!(read_text(root.path(), Path::new("link/text"), 30).is_err());
    assert!(read_text(root.path(), Path::new("../text"), 30).is_err());
    assert!(read_text(root.path(), Path::new("big"), 4).is_err());
}

#[test]
fn symbol_picker_treats_underscore_as_literal_and_ranks_prefixes_first() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(
        root.join("main.rs"),
        "fn prefix_run_job() {}\nfn runXjob() {}\nfn run_job() {}",
    )
    .unwrap();
    let mut index = SymbolIndex::open(&dir.path().join("symbols.db")).unwrap();
    index
        .refresh(&root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    let hits = index
        .search("RUN_JOB", Some(SymbolKind::Definition), 2)
        .unwrap();
    assert_eq!(
        hits.into_iter()
            .map(|symbol| symbol.name)
            .collect::<Vec<_>>(),
        ["run_job", "prefix_run_job"]
    );
    assert!(index.search("%", None, 10).unwrap().is_empty());
    assert!(index.search("\\", None, 10).unwrap().is_empty());
    assert_eq!(index.find("run_job", None, 10).unwrap().len(), 1);
}

#[test]
fn search_distinguishes_a_full_page_from_results_omitted_by_limits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("a.txt"), "needle").unwrap();
    fs::write(root.join("b.txt"), "needle").unwrap();
    let cancel = AtomicBool::new(false);
    let mut options = SearchOptions {
        max_results: 2,
        ..Default::default()
    };
    let report = search_with_status(root, "needle", &options, &cancel).unwrap();
    assert_eq!(report.hits.len(), 2);
    assert!(!report.result_limit_reached);
    options.max_results = 1;
    assert!(
        search_with_status(root, "needle", &options, &cancel)
            .unwrap()
            .result_limit_reached
    );
    options.max_files = 1;
    let report = search_with_status(root, "needle", &options, &cancel).unwrap();
    assert!(!report.result_limit_reached);
    assert!(report.file_limit_reached);
}

#[cfg(unix)]
#[test]
fn checked_save_rejects_an_indirect_symlink_outside_the_repository() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(outside.path().join("nested")).unwrap();
    fs::write(outside.path().join("nested/file"), "original").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
    let relative = Path::new("link/nested/file");
    assert!(save_checked_in(root.path(), relative, "original", "replacement").is_err());
    assert_eq!(
        fs::read_to_string(outside.path().join("nested/file")).unwrap(),
        "original"
    );
    assert!(
        save_checked(
            &root.path().canonicalize().unwrap().join(relative),
            "original",
            "replacement"
        )
        .is_err()
    );
}

#[cfg(unix)]
#[test]
fn search_uses_the_configured_git_executable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("file"), "needle").unwrap();
    let git = dir.path().join("missing-git");
    let options = SearchOptions {
        git_executable: Some(git),
        ..Default::default()
    };
    assert!(search(&root, "needle", &options, &AtomicBool::new(false)).is_err());
}

#[cfg(unix)]
#[test]
fn search_cancels_while_git_waits_for_output() {
    use std::{
        os::unix::fs::PermissionsExt,
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let git = dir.path().join("git");
    let started = dir.path().join("started");
    fs::write(&git, "#!/bin/sh\n: > started\nexec sleep 30\n").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o700)).unwrap();
    let options = SearchOptions {
        git_executable: Some(git),
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let begin = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !started.exists() && begin.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true, Ordering::Relaxed);
        });
        let result = search(dir.path(), "needle", &options, &cancel);
        assert!(format!("{:#}", result.unwrap_err()).contains("cancelled"));
    });
    assert!(started.exists());
    assert!(begin.elapsed() < Duration::from_secs(5));
}

#[test]
fn project_lookup_sorts_paths_and_resolves_lines_and_columns() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(root.join("service")).unwrap();
    fs::write(
        root.join("service/order.go"),
        "package orders\n订单 Find\nFindAll\n",
    )
    .unwrap();
    fs::write(root.join("myorder.go"), "order.go\n").unwrap();
    let cancel = AtomicBool::new(false);
    let options = SearchOptions::default();
    let paths = list_files(root, 50).unwrap();
    let lookup = |q| project_lookup(root, &paths, q, SearchMode::Smart, &options, &cancel).unwrap();
    let r = lookup("order.go:2:4");
    assert_eq!(r.path_hits, 1);
    assert_eq!(r.report.hits.len(), 1);
    let hit = &r.report.hits[0];
    assert_eq!(
        (&*hit.path, hit.line, hit.column),
        (Path::new("service/order.go"), 2, 4)
    );
    let r = lookup("order.go");
    assert_eq!(r.path_hits, 2);
    assert_eq!(r.report.hits.len(), 3);
    assert_eq!(r.report.hits[0].path, Path::new("service/order.go"));
    let options = SearchOptions {
        whole_word: true,
        ..options
    };
    let r = project_lookup(root, &paths, "Find", SearchMode::Text, &options, &cancel).unwrap();
    assert_eq!(r.report.hits.len(), 1);
    assert_eq!(r.report.hits[0].column, 4);
    assert!(
        project_lookup(
            root,
            &paths,
            "order.go:0",
            SearchMode::Files,
            &options,
            &cancel
        )
        .is_err()
    );
}

#[test]
fn patch_tokens_follow_each_snapshot_through_unicode_crlf_and_multiline_context() {
    let before =
        "package demo\r\n/* 本地\r\n备注 */\r\nfunc 读取() string { return \"旧\\n\" }\r\n";
    let after = "package demo\r\n// 新说明\r\nfunc 读取() string { return \"新\\n\" }\r\n";
    let cancel = AtomicBool::new(false);
    let rows = highlighted_diff(Path::new("demo.go"), before, after, &cancel).unwrap();
    let left = rows
        .iter()
        .filter_map(|r| r.old.as_ref())
        .collect::<Vec<_>>();
    let right = rows
        .iter()
        .filter_map(|r| r.new.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(left[2].highlights[0].kind, "comment");
    assert_eq!(left[2].highlights[0].range, 0..left[2].text.len());
    for line in [left[3], right[2]] {
        assert!(
            line.highlights
                .iter()
                .any(|h| h.kind == "function" && &line.text[h.range.clone()] == "读取")
        );
        assert!(
            line.highlights
                .iter()
                .any(|h| h.kind == "string.escape" && &line.text[h.range.clone()] == "\\n")
        );
    }
    for line in left.iter().chain(&right) {
        assert!(
            line.highlights
                .iter()
                .all(|h| line.text.get(h.range.clone()).is_some())
        );
        assert!(
            line.highlights
                .windows(2)
                .all(|a| a[0].range.end <= a[1].range.start)
        );
    }
    assert_eq!(
        highlighted_diff(Path::new("plain.txt"), before, after, &cancel).unwrap(),
        diff(before, after)
    );
    assert!(highlighted_diff(Path::new("demo.go"), before, after, &AtomicBool::new(true)).is_err());
}

#[test]
fn project_path_round_trips_absolute_relative_and_multiline_locations() {
    use alula_code::{SearchMode, project_lookup};
    use std::path::PathBuf;
    let root = Path::new("/tmp/示例 repo");
    let files = [PathBuf::from("src/a b.go"), PathBuf::from("test/a b.go")];
    let run = |q: &str| {
        project_lookup(
            root,
            &files,
            q,
            SearchMode::Files,
            &Default::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
    };
    for q in [
        "src/a b.go:12-16",
        "/tmp/示例 repo/src/a b.go:12-16",
        "file:///tmp/示例 repo/src/a b.go:12",
        "./src/a b.go:12",
    ] {
        let out = run(q).unwrap();
        assert_eq!(out.report.hits.len(), 1);
        assert_eq!(out.report.hits[0].line, 12);
        assert_eq!(out.report.hits[0].path, files[0]);
    }
    assert!(run("/other/src/a b.go:2").unwrap().report.hits.is_empty());
    assert!(run("src/a b.go:12-3").is_err());
}

#[test]
fn create_exclusively_and_merge_definition_hits() {
    use alula_code::{SymbolIndex, create_project_file, project_search};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let file = std::path::Path::new("Example.rs");
    create_project_file(&root, file).unwrap();
    std::fs::write(root.join(file), "fn Example() {}\n// Example text\n").unwrap();
    for invalid in [
        "Example.rs",
        "../outside",
        ".git/new",
        "/tmp/test",
        ".GiT/config",
    ] {
        assert!(create_project_file(&root, std::path::Path::new(invalid)).is_err());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join(".git"), root.join("link")).unwrap();
        assert!(create_project_file(&root, std::path::Path::new("link/test")).is_err());
        assert!(!root.join(".git/test").exists());
    }
    let external = tempfile::tempdir().unwrap();
    let db = external.path().join("search.db");
    let cancel = Default::default();
    let options = Default::default();
    SymbolIndex::open(&db)
        .unwrap()
        .refresh(&root, &options, &cancel)
        .unwrap();
    let result = project_search(
        &root,
        &[file.into()],
        "Example",
        Some(&db),
        &options,
        &cancel,
    )
    .unwrap();
    assert_eq!(
        (
            result.path_hits,
            result.symbol_hits,
            result.report.hits.len()
        ),
        (1, 1, 3)
    );
    assert_eq!(result.report.hits[2].line, 2);
    std::fs::write(root.join(file), "// Example moved").unwrap();
    let stale = project_search(
        &root,
        &[file.into()],
        "Example",
        Some(&db),
        &options,
        &cancel,
    )
    .unwrap();
    assert_eq!(stale.symbol_hits, 0);
    assert_eq!(stale.report.hits[1].text, "// Example moved");
}

#[test]
fn scoped_search_filters_index_paths_and_text_without_losing_utf8_hit_positions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src/vendor")).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let prefix = "世界 ".repeat(140);
    for path in ["src/Target.rs", "src/vendor/Target.rs", "Target.txt"] {
        fs::write(
            root.join(path),
            format!("fn Target() {{}}\n// {prefix}Target17 Target19x Target21\n"),
        )
        .unwrap();
    }
    let cancel = AtomicBool::new(false);
    let db = temp.path().join("index.db");
    let paths = list_files(&root, 100).unwrap();
    SymbolIndex::open(&db)
        .unwrap()
        .refresh(&root, &SearchOptions::default(), &cancel)
        .unwrap();
    let mut options = SearchOptions {
        scope: FileScope::parse("*.rs, !vendor/").unwrap(),
        ..Default::default()
    };
    let run =
        |q, options: &SearchOptions| project_search(&root, &paths, q, Some(&db), options, &cancel);
    let lookup = run("Target", &options).unwrap();
    assert_eq!(
        (
            lookup.path_hits,
            lookup.symbol_hits,
            lookup.report.hits.len()
        ),
        (1, 1, 5)
    );
    assert!(
        lookup
            .report
            .hits
            .iter()
            .all(|h| h.path == Path::new("src/Target.rs"))
    );
    assert_eq!(
        run("src/Target.rs:2:3", &options).unwrap().report.hits[0].column,
        3
    );
    options.regex = true;
    options.whole_word = true;
    let hits = run(r"Target1\d|Target21", &options).unwrap().report.hits;
    assert_eq!(hits.len(), 2);
    for (hit, word, column) in [(&hits[0], "Target17", 424), (&hits[1], "Target21", 443)] {
        assert_eq!(hit.column, column);
        assert_eq!(&hit.text[hit.matched.clone()], word);
        assert!(hit.text.starts_with('…'));
    }
    assert!(run("[", &options).is_err());
    assert!(run("^", &options).unwrap().report.hits.is_empty());
    assert!(FileScope::parse("[").is_err());
}

#[test]
fn create_project_folder_is_exclusive_and_stays_inside_the_project() {
    use alula_code::create_project_folder;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    create_project_folder(&root, Path::new("空 目录")).unwrap();
    create_project_folder(&root, Path::new("空 目录/child.md")).unwrap();
    assert!(root.join("空 目录/child.md").is_dir());
    std::fs::write(root.join("a.txt"), "保留").unwrap();
    for invalid in [
        "",
        ".",
        "..",
        ".GiT",
        "空 目录/.git",
        "空 目录",
        "a.txt",
        "空 目录/../跳出",
        "缺失/子目录",
    ] {
        assert!(
            create_project_folder(&root, Path::new(invalid)).is_err(),
            "{invalid}"
        );
    }
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "保留");
    let outside = tempfile::tempdir().unwrap();
    assert!(create_project_folder(&root, &outside.path().join("absolute")).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
        assert!(create_project_folder(&root, Path::new("link/subdir")).is_err());
        assert!(!outside.path().join("subdir").exists());
    }
}
