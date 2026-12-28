use alula_code::{
    FileScope, Lookup, SearchOptions, TextIndex, navigation::Revision, project_search,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

fn indexed(root: &Path, files: &[PathBuf], limit: usize, count: usize) -> SearchOptions {
    let index = TextIndex::build(root, files, limit, &AtomicBool::new(false)).unwrap();
    assert_eq!(index.len(), count);
    assert!(index.bytes() > 0);
    SearchOptions {
        text_index: Some(index),
        cache: Some(Default::default()),
        max_file_bytes: limit,
        ..Default::default()
    }
}

fn compare(root: &Path, files: &[PathBuf], query: &str, options: &SearchOptions) -> Lookup {
    let search =
        |opts| project_search(root, files, query, None, opts, &AtomicBool::new(false)).unwrap();
    let indexed = search(options);
    let fresh = search(&SearchOptions {
        text_index: None,
        cache: None,
        ..options.clone()
    });
    assert_eq!(indexed.report, fresh.report, "{query}");
    assert_eq!(indexed.path_hits, fresh.path_hits, "{query}");
    assert_eq!(indexed.symbol_hits, fresh.symbol_hits, "{query}");
    indexed
}

#[test]
fn first_search_across_repositories_preserves_unicode_rules_and_late_definitions() {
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
    let files = ["a/main.go", "z/main.go"].map(PathBuf::from);
    let calls =
        "package a\r\n// 中文 Kelvin ſearch ΣΟΣ\r\nfunc run() { FetchUser(); FetchUser() }\r\n";
    let body =
        "package z\n// 中文 Kelvin Search σος\nfunc FetchUser() {}\nfunc FetchUserMore() {}\n";
    fs::write(root.join(&files[0]), calls).unwrap();
    fs::write(root.join(&files[1]), body).unwrap();
    let status = || ["a", "z"].map(|repo| git(repo, &["status", "--porcelain"]));
    let before = status();
    let mut options = indexed(root, &files, 4096, 2);
    for (word, sensitive, whole, regex, count) in [
        ("FetchUser", true, false, false, 4),
        ("F", true, false, false, 4),
        ("Fe", true, false, false, 4),
        ("fetchuser", true, false, false, 0),
        ("fetchuser", false, true, false, 3),
        ("中文", true, false, false, 2),
        ("kelvin", false, true, false, 2),
        ("Kelvin", false, true, false, 2),
        ("search", false, false, false, 2),
        ("σοσ", false, false, false, 2),
        (r"^// 中文 \S+ .*", true, false, true, 2),
    ] {
        options.case_sensitive = sensitive;
        options.whole_word = whole;
        options.regex = regex;
        let result = compare(root, &files, word, &options);
        assert_eq!(result.report.hits.len(), count, "{word}");
    }
    options.regex = false;
    options.max_results = 2;
    let page = compare(root, &files, "FetchUser", &options);
    assert!(page.report.result_limit_reached);
    assert_eq!(page.symbol_hits, 1);
    let hit = &page.report.hits[0];
    assert_eq!((&hit.path, hit.line, hit.column), (&files[1], 3, 6));
    assert_eq!(hit.revision, Some(Revision::of(body)));
    assert_eq!(status(), before);
}

#[test]
fn stamp_validation_rechecks_equal_size_edits_and_inventory_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let files = ["a.txt", "b.txt", "c.txt"].map(PathBuf::from);
    let old = "before FormerName";
    let new = "before TargetName";
    assert_eq!(old.len(), new.len());
    for (file, text) in files.iter().zip([old, old, new]) {
        fs::write(root.join(file), text).unwrap();
    }
    let mut options = indexed(root, &files, 1024, 3);
    let run = |paths: &[PathBuf], query, opts: &SearchOptions| {
        compare(root, paths, query, opts)
            .report
            .hits
            .into_iter()
            .map(|hit| hit.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(run(&files, "Target", &options), [files[2].clone()]);
    options.scope = FileScope::parse("c.txt").unwrap();
    options.max_files = 1;
    assert_eq!(run(&files, "TargetName", &options), [files[2].clone()]);
    options.scope = FileScope::default();
    options.max_files = 10;
    fs::write(root.join(&files[0]), new).unwrap();
    let dest = root.join(&files[1]);
    let modified = dest.metadata().unwrap().modified().unwrap();
    let replacement = root.join("tmp");
    fs::write(&replacement, new).unwrap();
    fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(replacement, dest).unwrap();
    assert_eq!(run(&files, "TargetName", &options), files);
    fs::remove_file(root.join(&files[2])).unwrap();
    fs::write(root.join("new.txt"), new).unwrap();
    let changed = ["new.txt", "c.txt", "a.txt"].map(PathBuf::from);
    assert_eq!(
        run(&changed, "TargetName", &options),
        [changed[0].clone(), files[0].clone()]
    );
}

#[test]
fn excluded_files_are_reconsidered_when_limits_change_and_links_never_escape() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    let files = ["small", "large", "link", "alias/file", "../file"].map(PathBuf::from);
    fs::write(root.join("small"), "FindThis").unwrap();
    fs::write(root.join("large"), "FindThis!").unwrap();
    fs::write(tmp.path().join("file"), "FindThis").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../file", root.join("link")).unwrap();
        std::os::unix::fs::symlink("..", root.join("alias")).unwrap();
    }
    let mut options = indexed(&root, &files, 8, 1);
    let first = compare(&root, &files, "Find", &options);
    assert_eq!(first.report.hits.len(), 1);
    assert_eq!(first.report.hits[0].path, files[0]);
    options.max_file_bytes = 9;
    let next = compare(&root, &files, "FindThis", &options);
    assert_eq!(next.report.hits.len(), 2);
    assert_eq!(next.report.hits[1].path, files[1]);
    let cancelled = AtomicBool::new(true);
    assert!(TextIndex::build(&root, &files, 9, &cancelled).is_err());
    assert!(project_search(&root, &files, "FindThis", None, &options, &cancelled).is_err());
}

#[test]
fn searches_keep_the_same_order_before_during_and_after_background_publication() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let files: Vec<_> = (0..520)
        .map(|i| PathBuf::from(format!("{i}.txt")))
        .collect();
    let matches = [0, 255, 256, 511, 512, 519];
    for i in matches {
        fs::write(root.join(&files[i]), "needle-value").unwrap();
    }
    let padding = "unrelated ".repeat(16_384);
    fs::write(root.join(&files[1]), &padding).unwrap();
    let index = TextIndex::new(files.len());
    let options = SearchOptions {
        text_index: Some(index.clone()),
        cache: Some(Default::default()),
        ..Default::default()
    };
    let search = || compare(root, &files, "needle-value", &options).report;
    let before = search();
    assert_eq!(
        before.hits.iter().map(|h| &h.path).collect::<Vec<_>>(),
        matches.map(|i| &files[i])
    );
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let task = scope.spawn(|| index.populate(root, &files, options.max_file_bytes, &cancel));
        assert_eq!(search(), before);
        task.join().unwrap().unwrap();
    });
    assert_eq!(index.len(), matches.len() + 1);
    assert!(index.bytes() < padding.len());
    assert_eq!(search(), before);
}

#[cfg(unix)]
#[test]
fn large_index_keeps_bounded_resident_filters_and_preserves_matches_across_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let padding = "ordinary text ".repeat(310);
    fs::write(root.join("filler"), &padding).unwrap();
    fs::write(root.join("match"), format!("{padding}needleAcrossBlocks")).unwrap();
    let mut files = vec![PathBuf::from("filler"); 4097];
    for i in [0, 255, 256, 999, 3000, 4096] {
        files[i] = "match".into();
    }
    let options = indexed(root, &files, 8192, files.len());
    let index = options.text_index.as_ref().unwrap();
    assert!(index.heap_bytes() < 512 * 1024);
    assert!(index.bytes() > 2 * 1024 * 1024);
    assert_eq!(
        compare(root, &files, "needleAcrossBlocks", &options)
            .report
            .hits
            .len(),
        6
    );
    fs::write(root.join("match"), format!("{padding}changeAfterIndex")).unwrap();
    assert_eq!(
        compare(root, &files, "changeAfterIndex", &options)
            .report
            .hits
            .len(),
        6
    );
}

#[test]
fn realigning_drops_the_previous_paths_without_invalidating_pending_queries() {
    use std::sync::Arc;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let initial = Arc::new(vec![PathBuf::from("b"), PathBuf::from("d")]);
    let previous = Arc::downgrade(&initial);
    let mut index = TextIndex::for_inventory(initial.clone());
    let cancel = AtomicBool::new(false);
    for name in ["a", "b", "c", "d"] {
        fs::write(
            root.join(name),
            if name == "b" { "absent" } else { "needle" },
        )
        .unwrap();
    }
    index.populate(root, &initial, 1024, &cancel).unwrap();
    let pending = SearchOptions {
        text_index: Some(index.clone()),
        ..Default::default()
    };
    let changed = Arc::new(vec!["a".into(), "b".into(), "d".into()]);
    assert!(index.realign(changed.clone()));
    assert_eq!(
        compare(root, &initial, "needle", &pending)
            .report
            .hits
            .len(),
        1
    );
    drop(pending);
    drop(initial);
    assert!(previous.upgrade().is_none());
    let latest = Arc::new(vec!["b".into(), "c".into(), "d".into()]);
    assert!(index.realign(latest.clone()));
    assert_eq!(Arc::strong_count(&changed), 1);
    let options = SearchOptions {
        text_index: Some(index),
        ..Default::default()
    };
    assert_eq!(
        compare(root, &latest, "needle", &options).report.hits.len(),
        2
    );
}
