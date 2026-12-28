use alula_code::constant_ranges;
use std::{fs, ops::Range, path::Path, sync::atomic::AtomicBool};

fn ranges(root: &Path, source: &str) -> Vec<Range<usize>> {
    constant_ranges(
        Some(&alula_code::HighlightProject::new(root)),
        Path::new("use.go"),
        source,
        &AtomicBool::new(false),
    )
    .unwrap()
}

fn check(root: &Path, marked: &str) {
    let mut text = String::new();
    let mut expected = Vec::new();
    for (i, s) in marked.split('§').enumerate() {
        if i % 2 == 1 {
            expected.push(text.len()..text.len() + s.len());
        }
        text.push_str(s);
    }
    assert_eq!(ranges(root, &text), expected);
}

#[test]
fn declarations_and_uses_follow_lexical_scope_and_keep_initializer_bindings() {
    let repo = tempfile::tempdir().unwrap();
    check(
        repo.path(),
        r#"package demo
var early = §MaxAge§
const (
    §MaxAge§, §minAge§ = 10, 1
    §Next§ = §MaxAge§ + 1
    §Later§
    _ = 9
)
type Row struct { MaxAge int }
func test(r Row, minAge int) {
    _ = "中文 MaxAge" // MaxAge
    _ = Row{MaxAge: §MaxAge§}
    _ = r.MaxAge + minAge
    _ = map[int]int{§MaxAge§: §Next§}
    if MaxAge := §MaxAge§; MaxAge > 0 {
        _ = MaxAge
        const §hidden§ = 1
        _ = func() int { return §hidden§ }()
    }
    _ = §MaxAge§
    { var Next = §Next§; _ = Next }
    for _, Next := range []int{§Next§} { _ = Next }
    _ = §Next§
    switch Next := any(§Next§).(type) { case int: _ = Next }
    select { case Next := <-make(chan int): _ = Next; default: _ = §Next§ }
}
var unknown = hidden
"#,
    );
}

#[test]
fn diff_uses_the_same_file_binding_without_a_project() {
    let text = "package p\nconst maxAge = 2\nvar a = maxAge\nfunc f(maxAge int) { _ = maxAge }\n";
    let highlights = alula_code::highlight(Path::new("a.go"), text).unwrap();
    for (i, (start, name)) in text.match_indices("maxAge").enumerate() {
        let range = start..start + name.len();
        let token = highlights.iter().find(|h| h.range == range).unwrap();
        assert_eq!(token.kind == "constant", i < 2, "{token:?}");
    }
}

#[test]
fn package_and_imported_constants_use_declared_package_names_and_aliases() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    for (path, source) in [
        ("go.mod", "module example.test/demo\n"),
        (
            "sibling.go",
            "package demo\nconst localLimit = 4\nvar ScreenWidth = 1\n",
        ),
        ("other.go", "package other\nconst Foreign = 3\n"),
        ("use.go", "package demo\nconst Stale = 9\n"),
        ("unit_test.go", "package demo\nconst TestOnly = 3\n"),
        (
            "model-lib/status.go",
            "package model\nconst ( Ready = iota; Waiting )\n",
        ),
        (
            "model-lib/next.go",
            "package model\nconst Done = 4\nvar Count = 2\n",
        ),
        (
            "types/values.go",
            "package types\nconst ( GracePeriod = 5; private = 6 )\n",
        ),
        ("shared/dot.go", "package shared\nconst Public = 1\n"),
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), source).unwrap();
    }
    check(
        root,
        r#"package demo
import (
    "example.test/demo/model-lib"
    mode "example.test/demo/types"
    . "example.test/demo/shared"
)
var age = §localLimit§ + ScreenWidth + Foreign + TestOnly + Stale + §Public§
var x = model.§Ready§ + model.§Waiting§ + model.§Done§ + model.Count
var y = mode.§GracePeriod§ + mode.private + types.GracePeriod
func f(mode struct{ GracePeriod int }) {
    _ = mode.GracePeriod + model.§Done§
    model := struct{ Done int }{Done: model.§Done§}
    _ = model.Done
    _ = x.model.Done
}
"#,
    );
    fs::write(
        root.join("types/values.go"),
        "package types\nvar GracePeriod = 5\n",
    )
    .unwrap();
    check(
        root,
        "package demo\nimport t \"example.test/demo/types\"\nvar x = t.GracePeriod\n",
    );
}

#[test]
fn scanning_is_bounded_cancellable_and_does_not_follow_links() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let source = "package p\nconst Good = 1\nvar x = Bad + Large + Link\n";
    let cancel = AtomicBool::new(false);
    for path in ["../bad.go", ".git/use.go", "/tmp/bad.go"] {
        assert!(
            constant_ranges(
                Some(&alula_code::HighlightProject::new(root)),
                Path::new(path),
                source,
                &cancel
            )
            .is_err()
        );
    }
    assert!(
        constant_ranges(
            Some(&alula_code::HighlightProject::new(root)),
            Path::new("use.go"),
            source,
            &AtomicBool::new(true)
        )
        .is_err()
    );
    fs::create_dir(root.join("dir.go")).unwrap();
    let large = root.join("large.go");
    fs::write(&large, "package p\nconst Large = 1\n//").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(9 * 1024 * 1024)
        .unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("bad.go"), "package p\nconst Link = 3\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("bad.go"), root.join("link.go")).unwrap();
    let start = source.find("Good").unwrap();
    let expected = start..start + 4;
    assert_eq!(ranges(root, source), std::slice::from_ref(&expected));
}
