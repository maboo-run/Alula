use alula_code::{HighlightProject, binding_highlights, highlight};
use std::{path::Path, sync::atomic::AtomicBool};

fn check(marked: &str) {
    let mut text = String::new();
    let mut expected = Vec::new();
    for (i, s) in marked.split('§').enumerate() {
        if i % 2 == 1 {
            expected.push(text.len()..text.len() + s.len());
        }
        text.push_str(s);
    }
    let path = Path::new("sample.go");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("sibling.go"),
        "package demo\nconst count = 4\n",
    )
    .unwrap();
    let project = HighlightProject::new(tmp.path());
    let editor = binding_highlights(Some(&project), path, &text, &AtomicBool::new(false)).unwrap();
    for spans in [highlight(path, &text).unwrap(), editor] {
        let actual = spans
            .iter()
            .filter(|s| s.kind == "variable.special")
            .map(|s| s.range.clone())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{text}");
    }
}

#[test]
fn parameters_include_receiver_callbacks_variadics_and_named_results() {
    check(
        r#"package demo
type Row struct{ count int }
func (§row§ *Row) Add(§count§, §offset§ int, §apply§ func(int) int, §rest§ ...int) (§sum§ int, §err§ error) {
    _ = "中文 count" // count
    §row§.count = §apply§(§count§) + §offset§
    §sum§ += §row§.count + len(§rest§)
    §err§ = nil
    _ = Row{count: §count§}
    _ = map[int]int{§count§: §sum§}
    return §sum§, §err§
}
func next() { _ = count }
"#,
    );
}

#[test]
fn short_declarations_distinguish_same_block_assignment_and_inner_shadowing() {
    check(
        r#"package demo
func work(§limit§ int, §items§ []int) (§total§ int) {
    §limit§, first := §limit§ + 1, 0
    §total§, second := first, §limit§
    if limit := §limit§; limit > 0 { §total§ += limit }
    { var limit = §limit§; _ = limit }
    for _, limit := range §items§ { §total§ += limit }
    for _, §limit§ = range §items§ { §total§ += §limit§ }
    switch limit := any(§limit§).(type) { case int: _ = limit }
    select { case limit := <-make(chan int): _ = limit; default: _ = §limit§ }
    §limit§++
    return §total§ + second + §limit§
}
"#,
    );
}

#[test]
fn closures_capture_outer_parameters_until_their_own_binding_takes_effect() {
    check(
        r#"package demo
const Size = 7
func calc(§Size§ int) int {
    captured := func() int { return §Size§ }
    fresh := func() int { Size, other := §Size§, 1; return Size + other }
    nested := func(§Size§ int) int { §Size§, b := §Size§, 1; return §Size§ + b }
    { const Size = 8; _ = Size }
    return captured() + fresh() + nested(§Size§)
}
var local = Size
"#,
    );
}

#[test]
fn parameter_scope_begins_in_body_not_in_subsequent_signature_types() {
    check(
        r#"package demo
const Width = 4
func pad(§Width§ int, §data§ [Width]byte) (§out§ [Width]byte) {
    copy(§out§[:§Width§], §data§[:])
    return §out§
}
"#,
    );
}
