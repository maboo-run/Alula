//! Outlines use the active editor snapshot. The workspace index remains on disk.
use super::*;
use std::path::Path;

#[gpui::test]
fn full_file_follows_deep_cursor_and_filters_last_symbol(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let mut code = String::from("package demo\n");
    for i in 0..3333 {
        code.push_str(&format!("func Handler{i:04}() {{\n // body\n}}\n"));
    }
    std::fs::write(tmp.path().join("a.go"), &code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| !s.drawers.outline.is_empty());
    cx.update(|_, cx| assert_eq!(view.read(cx).drawers.outline.len(), 3333));
    assert!(cx.debug_bounds("outline-count-3333").is_some());
    let list = cx.debug_bounds("outline-list").unwrap();
    assert!(cx.debug_bounds("outline-3332").is_none());
    cx.simulate_keystrokes("cmd-l");
    cx.simulate_input("8888");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(list.contains(&cx.debug_bounds("outline-active-2962").unwrap().center()));
    click(cx, "outline-filter");
    cx.simulate_input("Handler3332");
    cx.run_until_parked();
    assert!(cx.debug_bounds("outline-count-1/3333").is_some());
    assert!(list.contains(&cx.debug_bounds("outline-3332").unwrap().center()));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.reader.read(cx).cursor(),
            code.find("Handler3332").unwrap()
        );
        assert_eq!(s.session.offset(), code.find("Handler3332").unwrap());
    });
    click(cx, "outline-filter");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(list.contains(&cx.debug_bounds("outline-3332").unwrap().center()));
    click(cx, "outline-3331");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor(),
            code.find("Handler3331").unwrap()
        )
    });
    click(cx, "drawer");
    cx.simulate_keystrokes("cmd-l");
    cx.simulate_input("800");
    cx.simulate_keystrokes("enter");
    click(cx, "drawer");
    cx.run_until_parked();
    assert!(list.contains(&cx.debug_bounds("outline-active-266").unwrap().center()));
}

#[gpui::test]
fn dirty_outline_keeps_last_rows_and_jumps_in_live_text(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let disk = "package demo\nfunc First() {}\nfunc Last() {}\n";
    let path = tmp.path().join("a.go");
    std::fs::write(&path, disk).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 2);
    click(cx, "source-lock");
    cx.simulate_input("// 新增一行\n");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified);
        assert_eq!(s.drawers.outline.len(), 2);
    });
    assert!(cx.debug_bounds("outline-unsaved").is_some());
    // A click before debounce expiry must follow the declaration, not its old row.
    click(cx, "outline-1");
    poll_until(&view, cx, |s| {
        s.drawers
            .outline
            .last()
            .is_some_and(|v| v.target.position.row == 3)
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        let text = s.reader.read(cx).value();
        assert_eq!(s.reader.read(cx).cursor(), text.find("Last").unwrap());
        assert!(s.tools.editing && s.tools.modified && s.content == disk);
        assert_eq!(
            s.drawers.outline[1].target.source.git_path(),
            Some(Path::new("a.go"))
        );
    });
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("package demo\nfunc 暂时() {}\n");
    cx.simulate_keystrokes("cmd-a");
    let draft = "package demo\nfunc First() {}\nfunc 新增() {}\nfunc Last() {}\n";
    cx.simulate_input(draft);
    click(cx, "outline-filter");
    cx.simulate_input("新增");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 3);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.outline_query.read(cx).value().as_str(), "新增");
        assert!(s.drawers.outline.iter().all(|i| i.target.verify(draft)));
    });
    assert!(cx.debug_bounds("outline-count-1/3").is_some());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor(), draft.find("新增").unwrap());
        assert!(s.tools.modified && s.tools.editing && s.drawers.go_markers.is_empty());
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), disk);
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.drawers
                .outline
                .iter()
                .any(|i| i.label.contains("makeReport"))
    });
    cx.update(|_, cx| assert!(view.read(cx).outline_query.read(cx).value().is_empty()));
    click(cx, "tab-container-0");
    poll_until(&view, cx, |s| {
        s.tools.modified && s.drawers.outline.len() == 3
    });
    click(cx, "outline-2");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor(), draft.find("Last").unwrap());
        assert_eq!(s.reader.read(cx).value().as_str(), draft);
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), disk);
}

#[test]
fn typed_script_constants_keep_their_source_coordinates() {
    use alula_code::navigation::{OutlineKind, SourceId, outline_items};
    let tmp = tempfile::tempdir().unwrap();
    for ext in ["js", "ts", "tsx"] {
        let id = SourceId::project(tmp.path(), Path::new(&format!("values.{ext}"))).unwrap();
        let text = "export const LIMIT = 19;\n";
        let items = outline_items(&id, text.to_owned(), &Default::default()).unwrap();
        assert!(
            items.iter().any(|i| i.kind == OutlineKind::Constant
                && i.label == "LIMIT"
                && i.target.position.offset(text) == text.find("LIMIT")),
            "{ext}: {items:?}"
        );
    }
}

#[gpui::test]
fn quick_filter_and_undo_keep_the_workspace_index_on_disk(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let store = tempfile::tempdir().unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings_store = Some(alula_platform::SettingsStore::new(
                store.path().join("settings.json"),
            ));
        })
    });
    let tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.index_ready && !s.indexing
    });
    let (disk, index, generation) = cx.update(|_, cx| {
        let s = view.read(cx);
        (
            s.content.clone(),
            s.index_path.clone().unwrap(),
            s.index_generation,
        )
    });
    click(cx, "drawer");
    poll_until(&view, cx, |s| !s.drawers.outline.is_empty());
    let draft = "package demo\nfunc DraftOnly() {}\n";
    cx.simulate_keystrokes("cmd-e cmd-a");
    cx.simulate_input(draft);
    click(cx, "outline-filter");
    cx.simulate_input("draftonly");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.drawers
            .outline
            .first()
            .is_some_and(|v| v.label == "DraftOnly()")
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor(), draft.find("DraftOnly").unwrap());
        assert_eq!(s.index_generation, generation);
        assert!(s.tools.modified && s.tools.editing && s.content == disk);
    });
    let root = tmp.path().canonicalize().unwrap();
    let found = |name: &str| {
        !alula_code::navigation::open_index(&index, &root)
            .unwrap()
            .find(name, Some(alula_code::SymbolKind::Definition), 2)
            .unwrap()
            .is_empty()
    };
    assert!(found("run") && !found("DraftOnly"));
    cx.simulate_keystrokes("cmd-z");
    poll_until(&view, cx, |s| {
        !s.tools.modified
            && s.drawers
                .outline
                .first()
                .is_some_and(|v| v.label == "run()")
    });
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("a.go")).unwrap(),
        disk
    );
    cx.simulate_keystrokes("shift-cmd-z");
    poll_until(&view, cx, |s| {
        s.tools.modified
            && s.drawers
                .outline
                .first()
                .is_some_and(|v| v.label == "DraftOnly()")
    });
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| {
        !s.tools.modified && !s.indexing && s.index_generation > generation && s.index_ready
    });
    assert!(found("DraftOnly") && !found("run"));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("a.go")).unwrap(),
        draft
    );
}

#[gpui::test]
fn folded_owner_survives_insertions_and_filter_counts_only_hits(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let initial = "package demo\ntype Item struct {\n Name string\n Count int\n}\nfunc Tail() {}\n";
    std::fs::write(tmp.path().join("a.go"), initial).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 4);
    click(cx, "outline-fold-0");
    cx.simulate_keystrokes("cmd-e cmd-a");
    cx.simulate_input(&initial.replace("type Item", "func First() {}\ntype Item"));
    poll_until(&view, cx, |s| s.drawers.outline.len() == 5);
    let top = cx.debug_bounds("outline-1").unwrap().top();
    assert_eq!(cx.debug_bounds("outline-4").unwrap().top() - top, px(28.));
    click(cx, "outline-filter");
    cx.simulate_input("count");
    cx.run_until_parked();
    assert!(cx.debug_bounds("outline-count-1/5").is_some());
    assert!(
        cx.debug_bounds("outline-3").unwrap().top() > cx.debug_bounds("outline-1").unwrap().top()
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(cx.debug_bounds("outline-4").unwrap().top() - top, px(28.));
    click(cx, "outline-fold-1");
    assert!(cx.debug_bounds("outline-4").unwrap().top() > top + px(56.));
}

#[test]
fn parser_budget_counts_references_even_with_few_definitions() {
    use alula_code::navigation::{SourceId, outline_snapshot};
    let tmp = tempfile::tempdir().unwrap();
    let id = SourceId::project(tmp.path(), Path::new("bulk.go")).unwrap();
    let text = format!(
        "package demo\nvar Values = []int{{{}}}\nfunc Beyond() {{}}\n",
        "v,".repeat(100_001)
    );
    let snapshot = outline_snapshot(&id, text, &Default::default()).unwrap();
    assert!(snapshot.truncated);
    assert!(snapshot.items.iter().any(|i| i.label == "Values"));
    assert!(!snapshot.items.iter().any(|i| i.label == "Beyond()"));
}
