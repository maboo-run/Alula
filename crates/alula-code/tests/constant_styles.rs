use alula_code::{highlight, highlighted_diff};
use std::{path::Path, sync::atomic::AtomicBool};

#[test]
fn local_constants_keep_their_color_in_reference_and_diff() {
    for (name, text) in [
        ("a.go", "package p\nconst maxRows = 2\nvar rows = maxRows\n"),
        ("a.ts", "const maxRows = 1;\nlet rows = maxRows;\n"),
        (
            "a.java",
            "class A { static final int maxRows = 2;\n int rows = maxRows; }\n",
        ),
        (
            "a.c",
            "const int maxRows = 2;\nint f() { return maxRows; }\n",
        ),
        ("a.php", "<?php const maxRows = 2;\necho maxRows;\n"),
        (
            "a.rs",
            "const maxRows: i32 = 2;\nfn f() { let rows = maxRows; }\n",
        ),
    ] {
        let path = Path::new(name);
        let tokens = highlight(path, text).unwrap();
        let reference = text.rfind("maxRows").unwrap();
        assert!(
            tokens
                .iter()
                .any(|h| h.range == (reference..reference + 7) && h.kind == "constant"),
            "{name}: {tokens:?}"
        );
        let diff = highlighted_diff(
            path,
            text,
            &text.replace(" = 2", " = 3"),
            &AtomicBool::new(false),
        )
        .unwrap();
        for line in [diff[1].old.as_ref().unwrap(), diff[1].new.as_ref().unwrap()] {
            assert!(
                line.highlights
                    .iter()
                    .any(|h| h.kind == "constant" && &line.text[h.range.clone()] == "maxRows"),
                "{name}: {line:?}"
            );
        }
    }
}

#[test]
fn php_explicit_imports_and_external_class_constants() {
    let path = Path::new("worker.php");
    let source = r#"<?php
use const App\Settings\maxWait as limit;
use App\Config as Cfg;
echo Cfg::maxWait + limit + $limit + Cfg::maxWait() + Cfg::$maxWait;
echo Cfg::class;
"#;
    let tokens = highlight(path, source).unwrap();
    let at = |needle: &str| {
        let pos = source.find(needle).unwrap() + needle.len() - 1;
        tokens
            .iter()
            .find(|h| h.range.contains(&pos))
            .map(|h| h.kind)
    };
    assert_eq!(at("echo Cfg::maxWait"), Some("constant"));
    assert_eq!(at("+ limit"), Some("constant"));
    assert_ne!(at("$limit"), Some("constant"));
    assert_ne!(at("+ Cfg::maxWait"), Some("constant"));
    assert_ne!(at("Cfg::$maxWait"), Some("constant"));
    assert_ne!(at("Cfg::class"), Some("constant"));
}

#[test]
fn only_worktree_rows_resolve_project_and_custom_sdk_constants() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let sdk = dir.path().join("sdk");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(sdk.join("src/clock")).unwrap();
    std::fs::write(
        project.join("flags.go"),
        "package demo\nconst useUtc=true\n",
    )
    .unwrap();
    std::fs::write(
        sdk.join("src/clock/layout.go"),
        "package clock\nconst FullDate=2\n",
    )
    .unwrap();
    let body = "package demo\nimport \"clock\"\nvar enabled=useUtc\nvar format=clock.FullDate\n";
    let ctx = alula_code::HighlightProject {
        root: &project,
        go_paths: [Some(sdk), None, None],
    };
    // Exercise the parallel path with separate snapshots. Project bindings
    // belong only to the working copy, including when the syntax matches.
    for body in [
        body.to_owned(),
        format!("{body}{}", "// filler\n".repeat(1200)),
    ] {
        let rows = alula_code::highlighted_project_diff(
            Some(&ctx),
            Path::new("main.go"),
            &body,
            &body,
            &Default::default(),
        )
        .unwrap();
        for row in &rows[2..4] {
            let constant =
                |line: &alula_code::DiffLine| line.highlights.iter().any(|h| h.kind == "constant");
            assert!(!constant(row.old.as_ref().unwrap()));
            assert!(constant(row.new.as_ref().unwrap()));
        }
    }
}

#[test]
fn diff_preview_has_the_final_alignment_and_emphasis_before_syntax() {
    let tail = "// 说明\n".repeat(1400);
    let old = format!("package demo\nvar count = 42\n{tail}");
    let new = format!("package demo\nvar count = 43\n{tail}");
    let mut preview = None;
    let mut rows = alula_code::progressive_project_diff(
        None,
        Path::new("counter.go"),
        &old,
        &new,
        &Default::default(),
        |plain| preview = Some(plain.to_vec()),
    )
    .unwrap();
    let preview = preview.unwrap();
    assert!(!preview[1].new.as_ref().unwrap().changed.is_empty());
    assert!(!rows[1].new.as_ref().unwrap().highlights.is_empty());
    for row in &mut rows {
        for line in row.old.iter_mut().chain(row.new.iter_mut()) {
            line.highlights.clear();
        }
    }
    assert_eq!(rows, preview);
}
