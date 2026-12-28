use alula_code::{
    FileScope, SearchMode, SearchOptions, navigation::Revision, project_lookup, project_search,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

#[test]
fn scoped_parent_query_counts_only_selected_files_and_keeps_live_revisions() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for child in ["a", "z"] {
        let repo = root.join(child);
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join("api.go"), "package api\nfunc LookupOrder() {}\n").unwrap();
    }
    let status = || ["a", "z"].map(|p| git(&root.join(p), &["status", "--porcelain"]));
    let before = status();
    let mut paths: Vec<PathBuf> = (0..25_001)
        .map(|i| format!("a/generated/{i}.go").into())
        .collect();
    paths.insert(0, "a/api.go".into());
    paths.push("z/api.go".into());
    let mut options = SearchOptions {
        scope: FileScope::parse("z/").unwrap(),
        max_files: 1,
        ..Default::default()
    };
    let search = |options: &SearchOptions| {
        project_search(
            root,
            &paths,
            "LookupOrder",
            None,
            options,
            &AtomicBool::new(false),
        )
        .unwrap()
        .report
    };
    let report = search(&options);
    assert_eq!(report.hits.len(), 1);
    assert!(!report.file_limit_reached);
    let hit = &report.hits[0];
    assert_eq!(
        (&*hit.path, hit.line, hit.column),
        (Path::new("z/api.go"), 2, 6)
    );
    assert_eq!(&hit.text[hit.matched.clone()], "LookupOrder");
    assert_eq!(
        hit.revision,
        Some(Revision::of("package api\nfunc LookupOrder() {}\n"))
    );
    fs::write(root.join("z/api.go"), "package api\n").unwrap();
    assert!(search(&options).hits.is_empty());
    options.scope = FileScope::default();
    let limited = search(&options);
    assert!(limited.file_limit_reached);
    assert_eq!(limited.hits[0].path, Path::new("a/api.go"));
    assert_eq!(status(), before);
}

#[test]
fn busy_parent_search_keeps_a_late_definition_ahead_of_repeated_calls() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for child in ["a", "z"] {
        fs::create_dir(root.join(child)).unwrap();
        git(&root.join(child), &["init", "-q"]);
    }
    let files: Vec<PathBuf> = ["a/calls.go", "z/worker.go"].map(PathBuf::from).into();
    let calls = format!(
        "package a\nfunc use() {{\n{} }}\n",
        "w.LoadTicket()\n".repeat(501)
    );
    let target = "package z\n// func LoadTicket() {}\nfunc (工 Worker) LoadTicket() {}\n";
    fs::write(root.join(&files[0]), calls).unwrap();
    fs::write(root.join(&files[1]), target).unwrap();
    let status = || ["a", "z"].map(|p| git(&root.join(p), &["status", "--porcelain"]));
    let before = status();
    let cancel = AtomicBool::new(false);
    let mut options = SearchOptions {
        case_sensitive: false,
        ..Default::default()
    };
    let run = |options: &SearchOptions| {
        project_search(root, &files, "loadticket", None, options, &cancel).unwrap()
    };
    let result = run(&options);
    assert!(result.report.result_limit_reached);
    assert_eq!(result.report.hits.len(), options.max_results);
    assert_eq!(result.symbol_hits, 1);
    let hit = &result.report.hits[0];
    assert_eq!((hit.path.as_path(), hit.line), (files[1].as_path(), 3));
    assert_eq!(hit.column, "func (工 Worker) ".len() + 1);
    assert_eq!(&hit.text[hit.matched.clone()], "LoadTicket");
    assert_eq!(hit.revision, Some(Revision::of(target)));
    options.scope = FileScope::parse("a/").unwrap();
    assert_eq!(run(&options).symbol_hits, 0);
    options.scope = FileScope::default();
    options.regex = true;
    assert_eq!(run(&options).symbol_hits, 0);
    assert_eq!(status(), before);
}

#[test]
#[cfg(unix)]
fn batch_reader_does_not_follow_links_or_return_binary_or_oversized_matches() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("leak"), "target").unwrap();
    fs::create_dir(root.join("a")).unwrap();
    fs::write(root.join("a/first"), "target").unwrap();
    std::os::unix::fs::symlink(other.path().join("leak"), root.join("a/link")).unwrap();
    std::os::unix::fs::symlink(other.path(), root.join("b")).unwrap();
    fs::write(root.join("a/binary"), b"target\0").unwrap();
    fs::write(root.join("a/large"), "target!!!").unwrap();
    fs::write(root.join("last"), "target").unwrap();
    let paths = [
        "a/first",
        "a/link",
        "a/binary",
        "a/large",
        "b/leak",
        "a/../last",
        "last",
    ]
    .map(PathBuf::from);
    let options = SearchOptions {
        max_file_bytes: 8,
        ..Default::default()
    };
    let report = project_search(
        root,
        &paths,
        "target",
        None,
        &options,
        &AtomicBool::new(false),
    )
    .unwrap()
    .report;
    assert_eq!(
        report.hits.iter().map(|h| &h.path).collect::<Vec<_>>(),
        [&paths[0], &paths[6]]
    );
}

#[test]
fn large_search_keeps_serial_order_line_anchors_unicode_and_exact_limits() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let paths: Vec<_> = (0..1024)
        .map(|i| PathBuf::from(format!("unit-{i:04}.go")))
        .collect();
    let matches = [0, 255, 256, 512, 768, 1023];
    for i in matches {
        fs::write(root.join(&paths[i]), "skip\r\n中文 FindMe\r\nfindme\n").unwrap();
    }
    let cancel = AtomicBool::new(false);
    let lookup = |query, options: &SearchOptions| {
        project_lookup(root, &paths, query, SearchMode::Text, options, &cancel)
            .unwrap()
            .report
    };
    let mut options = SearchOptions {
        max_results: matches.len(),
        regex: true,
        ..Default::default()
    };
    let exact = lookup("^中文 FindMe$", &options);
    assert!(!exact.result_limit_reached);
    assert_eq!(
        exact
            .hits
            .iter()
            .map(|h| (&h.path, h.line))
            .collect::<Vec<_>>(),
        matches.map(|i| (&paths[i], 2))
    );
    options.regex = false;
    options.case_sensitive = false;
    options.whole_word = true;
    options.max_results = 7;
    let report = lookup("findme", &options);
    assert!(report.result_limit_reached);
    assert_eq!(report.hits.len(), 7);
    assert_eq!(report.hits[6].path, paths[512]);
    assert_eq!((report.hits[6].line, report.hits[6].column), (2, 4));
    for _ in 0..2 {
        assert_eq!(lookup("findme", &options), report);
    }
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(project_lookup(root, &paths, "findme", SearchMode::Text, &options, &cancel).is_err());
}

#[test]
fn refining_search_rechecks_edits_scope_and_matching_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let files = ["a/sub.go", "z/sub.go"].map(PathBuf::from);
    for path in &files {
        let repo = root.join(path.parent().unwrap());
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(root.join(path), "func FormerName() {}\n").unwrap();
    }
    let status = || ["a", "z"].map(|p| git(&root.join(p), &["status", "--porcelain"]));
    let before = status();
    let cancel = AtomicBool::new(false);
    let mut options = SearchOptions {
        cache: Some(Default::default()),
        ..Default::default()
    };
    let run = |word: &str, opts: &SearchOptions| {
        let lookup = |opts| project_search(root, &files, word, None, opts, &cancel).unwrap();
        let result = lookup(opts);
        let fresh = lookup(&SearchOptions {
            cache: None,
            ..opts.clone()
        });
        assert_eq!(result.report, fresh.report);
        result.report.hits
    };
    assert!(run("Target", &options).is_empty());
    let file = root.join(&files[1]);
    let modified = file.metadata().unwrap().modified().unwrap();
    let replacement = root.join("tmp.go");
    fs::write(&replacement, "func TargetName() {}\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(&replacement, &file).unwrap();
    assert_eq!(run("TargetName", &options)[0].path, files[1]);
    fs::write(root.join(&files[0]), "func TargetName() {}\n").unwrap();
    assert_eq!(run("TargetName", &options).len(), 2);
    options.scope = FileScope::parse("z/").unwrap();
    assert!(run("target", &options).is_empty());
    options.case_sensitive = false;
    assert_eq!(run("targetname", &options).len(), 1);
    options.scope = FileScope::default();
    options.whole_word = true;
    assert!(run("target", &options).is_empty());
    assert_eq!(run("targetname", &options).len(), 2);
    options.regex = true;
    assert_eq!(run("^func T.*Name", &options).len(), 2);
    options.regex = false;
    options.whole_word = false;
    assert!(run("TargetNameLonger", &options).is_empty());
    assert_eq!(run("Target", &options).len(), 2);
    assert_eq!(status(), before);
}

#[test]
fn cached_scans_keep_unvisited_candidates_and_recover_after_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let paths: Vec<_> = (0..1024)
        .map(|i| PathBuf::from(format!("file{i}.go")))
        .collect();
    fs::write(root.join(&paths[0]), "func Compute() {}\n".repeat(8)).unwrap();
    fs::write(root.join(&paths[1]), "func ComputeLater() {}\n").unwrap();
    fs::write(root.join(&paths[1023]), "func ComputeLast() {}\n").unwrap();
    let mut options = SearchOptions {
        max_results: 2,
        max_file_bytes: 4,
        cache: Some(Default::default()),
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let run = |word, opts: &SearchOptions| {
        project_lookup(root, &paths, word, SearchMode::Text, opts, &cancel)
            .unwrap()
            .report
    };
    assert!(run("Comp", &options).hits.is_empty());
    options.max_file_bytes = 1024;
    assert!(run("Compute", &options).result_limit_reached);
    assert_eq!(run("ComputeL", &options).hits.len(), 2);
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(project_search(root, &paths, "ComputeLa", None, &options, &cancel).is_err());
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(run("ComputeLast", &options).hits[0].path, paths[1023]);
}

#[test]
fn search_preserves_inventory_order_when_hits_span_many_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let paths: Vec<_> = (0..8192)
        .rev()
        .map(|i| PathBuf::from(format!("unit-{i}.go")))
        .collect();
    let matching = [0, 127, 255, 259, 620, 900, 2100, 3456, 4096, 6200, 8191];
    for idx in matching {
        fs::write(root.join(&paths[idx]), "Kelvin\r\nkelvin2\n").unwrap();
    }
    let mut options = SearchOptions {
        case_sensitive: false,
        cache: Some(Default::default()),
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    for limit in [2, 10, 11, 12] {
        options.max_results = limit;
        for query in ["kel", "kelvin", "kelvin2"] {
            let result =
                project_lookup(root, &paths, query, SearchMode::Text, &options, &cancel).unwrap();
            let expected: Vec<_> = matching
                .iter()
                .flat_map(|&i| {
                    let lines = if query == "kelvin2" { 2..=2 } else { 1..=2 };
                    let path = &paths[i];
                    lines.map(move |line| (path, line))
                })
                .collect();
            assert_eq!(result.report.result_limit_reached, expected.len() > limit);
            assert_eq!(
                result
                    .report
                    .hits
                    .iter()
                    .map(|h| (&h.path, h.line))
                    .collect::<Vec<_>>(),
                expected[..limit.min(expected.len())]
            );
        }
    }
}

#[test]
fn correcting_a_suffix_reconsiders_misses_from_the_longer_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["a.go", "b.go", "c.go"].map(PathBuf::from);
    for (path, name) in paths.iter().zip(["Other", "读Config", "读Context"]) {
        fs::write(tmp.path().join(path), format!("func {name}() {{}}")).unwrap();
    }
    let opts = SearchOptions {
        cache: Some(Default::default()),
        ..Default::default()
    };
    for (word, wanted) in [
        ("读Con", vec![1, 2]),
        ("读Conf", vec![1]),
        ("读Cont", vec![2]),
        ("读Co", vec![1, 2]),
        ("写Co", vec![]),
        ("Other", vec![0]),
    ] {
        let res = project_lookup(
            tmp.path(),
            &paths,
            word,
            SearchMode::Text,
            &opts,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            res.report.hits.iter().map(|h| &h.path).collect::<Vec<_>>(),
            wanted.iter().map(|&i| &paths[i]).collect::<Vec<_>>()
        );
    }
}
