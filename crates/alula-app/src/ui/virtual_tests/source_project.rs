use super::compare::git;
use super::*;
use std::{fs, path::Path};

#[gpui::test]
fn tabs_restore_source_and_both_scroll_axes_before_refresh(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let position = |cx: &mut gpui::VisualTestContext, root: &Path, code: &str| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            let reader = s.reader.read(cx);
            assert_eq!(s.root.as_deref(), Some(root));
            assert!(
                s.page == Page::Code && s.content_loaded && !s.busy,
                "{}",
                s.status
            );
            assert_eq!(s.selected.as_deref(), Some(Path::new("a.go")));
            assert_eq!(s.session.current(), s.selected);
            assert!(s.content == code && reader.value().as_str() == code);
            assert_eq!(
                s.filter.read(cx).value().as_str(),
                if code.starts_with("package left") {
                    ".go"
                } else {
                    ""
                }
            );
            let x = s.viewport.x[0].get();
            let y = reader.scroll_top();
            let row = s.viewport.first_visible();
            let tree = s.reading.tree_scroll.0.borrow().base_handle.offset().y;
            assert!(
                x > 0. && y > px(400.) && row > 10 && tree < px(-90.),
                "{x} {y:?} {row} {tree:?}"
            );
            (
                x,
                y,
                row,
                s.viewport.row_y(false, row),
                tree,
                s.reader.entity_id(),
                reader.cursor(),
            )
        })
    };
    let open = |cx: &mut gpui::VisualTestContext, name: &str, dx: f32, dy: f32| {
        let repo = test_repo(&view, cx);
        let root = repo.path().canonicalize().unwrap();
        let code = format!("package {name}\n")
            + &format!("// {name} {}\n", "column ".repeat(50)).repeat(180);
        fs::write(root.join("a.go"), &code).unwrap();
        for i in 0..48 {
            fs::write(root.join(format!("z{i}.go")), "").unwrap();
        }
        click(cx, "refresh");
        poll_until(&view, cx, |s| !s.busy && s.tree.len() == 50);
        click(cx, "file-0");
        poll_until(&view, cx, |s| s.content_loaded && s.content == code);
        if name == "left" {
            click(cx, "change-filter");
            cx.simulate_input(".go");
            cx.run_until_parked();
        }
        let pane = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
        let file = cx.debug_bounds("file-0").unwrap().center();
        for (position, x, y) in [(pane, 0., dy), (pane, dx, 0.), (file, 0., dy / 5.)] {
            cx.simulate_event(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(-x), px(-y))),
                touch_phase: TouchPhase::Started,
                ..Default::default()
            });
            cx.run_until_parked();
        }
        let expected = position(cx, &root, &code);
        let status = git(&root, &["status", "--porcelain"]);
        (repo, root, code, expected, status)
    };
    let (_first, a, left, first, status_a) = open(cx, "left", 147., 1694.5);
    let (_second, b, right, second, status_b) = open(cx, "right", 54., 793.5);
    assert_ne!(first, second);
    for _ in 0..2 {
        for (tab, root, code, expected) in [
            ("project-label-0", &a, &left, first),
            ("project-label-1", &b, &right, second),
        ] {
            click(cx, tab);
            // Check the click's first frame before polling the background file reader.
            assert_eq!(position(cx, root, code), expected);
            poll_until(&view, cx, |s| s.automatic_refresh.is_none() && !s.busy);
            assert_eq!(position(cx, root, code), expected);
        }
    }
    click(cx, "project-label-0");
    click(cx, "project-label-1");
    click(cx, "close-project-1");
    assert_eq!(position(cx, &a, &left), first);
    assert_eq!(git(&a, &["status", "--porcelain"]), status_a);
    assert_eq!(git(&b, &["status", "--porcelain"]), status_b);
}

#[gpui::test]
fn restored_source_refreshes_external_edits_only_in_its_project(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let first = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let second = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let unchanged = fs::read_to_string(second.path().join("a.go")).unwrap();
    let changed = "package updated\nfunc afterExternalEdit() {}\n";
    fs::write(first.path().join("a.go"), changed).unwrap();
    click(cx, "project-label-0");
    click(cx, "project-label-1");
    poll_until(&view, cx, |s| {
        s.automatic_refresh.is_none() && s.content_loaded
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), unchanged));
    click(cx, "project-label-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == changed);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).value().as_str(), changed);
        assert_eq!(s.selected.as_deref(), Some(Path::new("a.go")));
        assert!(!s.tools.modified);
    });
    assert_eq!(
        fs::read_to_string(first.path().join("a.go")).unwrap(),
        changed
    );
    assert_eq!(
        fs::read_to_string(second.path().join("a.go")).unwrap(),
        unchanged
    );
}

#[gpui::test]
fn plain_folder_keeps_folds_and_editing_after_a_project_switch(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("main.go");
    let code = "package main\nfunc main() {\n    println(42)\n}\n";
    fs::write(&path, code).unwrap();
    cx.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, cx, |s| s.folding.blocks.contains_key(&1));
    click(cx, "fold-row-1");
    click(cx, "drawer");
    poll_until(&view, cx, |s| !s.drawers.outline.is_empty());
    click(cx, "outline-filter");
    cx.simulate_input("main");
    cx.run_until_parked();
    let _repo = test_repo(&view, cx);
    click(cx, "project-label-0");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.plain_folder && s.content_loaded && s.index_path.is_none());
        assert_eq!(s.reader.read(cx).code_folds().first(), Some(&(2..4)));
        assert_eq!(s.content, code);
        assert_eq!(s.drawers.outline.len(), 1);
        assert_eq!(s.outline_query.read(cx).value().as_str(), "main");
    });
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("package edited");
    cx.run_until_parked();
    click(cx, "project-label-1");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified && s.plain_folder);
        assert_eq!(s.reader.read(cx).value().as_str(), "package edited");
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), code);
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(fs::read_to_string(&path).unwrap(), "package edited");
    click(cx, "project-label-1");
    fs::remove_file(&path).unwrap();
    click(cx, "project-label-0");
    poll_until(&view, cx, |s| s.load_error.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.content_loaded && !s.can_edit_source() && s.content.is_empty());
    });
}
