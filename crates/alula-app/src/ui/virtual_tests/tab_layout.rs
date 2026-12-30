use super::*;
use gpui::VisualTestContext;

#[gpui::test]
fn tab_layout_left_sidebar_preserves_right_tabs_and_drafts(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let dir = test_repo(&view, win);
    let status = || compare::git(dir.path(), &["status", "--porcelain"]);
    let before = status();
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_input("草稿 ");
    poll_until(&view, win, |s| s.tools.modified);
    let draft = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    let pane = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.tools.modified && s.tools.editing);
            assert_eq!(s.reader.read(cx).value(), draft);
            assert_eq!(s.reader.read(cx).cursor(), "草稿 ".len());
            s.reading.bounds[0].get()
        })
    };
    let choose = |win: &mut VisualTestContext, id| {
        win.simulate_keystrokes("cmd-,");
        click(win, "settings-files");
        click(win, id);
        win.simulate_keystrokes("escape");
    };
    // The first split at window creation uses the test surface's smaller
    // initial size. Reopening restores the user's saved tree width.
    win.update(|_, cx| {
        let settings = &view.read(cx).settings;
        assert!(!settings.right_tabs && !settings.wrap_tabs);
    });
    choose(win, "tab-placement-0");
    let top = pane(win);
    choose(win, "tab-placement-2");
    let reader = pane(win);
    let tabs = win.debug_bounds("right-file-tabs").unwrap();
    assert!(tabs.left() >= reader.right() && tabs.size.width >= px(160.));
    assert!(tabs.contains(&win.debug_bounds("close-tab-0").unwrap().center()));
    assert!(reader.top() < top.top() && reader.right() < top.right());
    assert!(tabs.contains(&win.debug_bounds("dirty-tab-0").unwrap().center()));
    for _ in 0..2 {
        click(win, "sidebar-toggle");
        let wider = pane(win);
        assert!(wider.left() < reader.left());
        assert_eq!(wider.right(), reader.right());
        assert_eq!(win.debug_bounds("right-file-tabs").unwrap(), tabs);
        win.simulate_keystrokes("cmd-1");
        assert_eq!(pane(win), reader);
    }
    win.simulate_resize(size(px(820.), px(570.)));
    let narrow = pane(win);
    let side = win.debug_bounds("right-file-tabs").unwrap();
    assert!(narrow.size.width > px(220.) && narrow.right() <= side.left());
    assert!(side.right() <= px(820.));
    assert!(side.contains(&win.debug_bounds("close-tab-0").unwrap().center()));
    win.simulate_resize(size(px(1400.), px(900.)));
    choose(win, "tab-placement-1");
    let wrapped = pane(win);
    assert!(wrapped.top() > reader.top() && wrapped.right() == top.right());
    win.update(|_, cx| assert!(view.read(cx).settings.wrap_tabs));
    choose(win, "tab-placement-0");
    assert_eq!(pane(win), top);
    assert_eq!(status(), before);
}

#[gpui::test]
fn tab_layout_right_survives_markdown_and_source_round_trip(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let dir = test_repo(&view, win);
    let note = dir.path().join("note.md");
    std::fs::write(&note, "# Note").unwrap();
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.right_tabs = true;
            s.settings.markdown_wide = true;
            s.settings.reduced_motion = true;
        })
    });
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| s.rendered.is_some());
    win.simulate_keystrokes("cmd-e cmd-down");
    win.simulate_input(" 草稿");
    poll_until(&view, win, |s| s.tools.modified);
    poll_until(&view, win, |s| !s.source_changes.diff.blocks.is_empty());
    let marks = source_changes::painted_marks(win);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].0, alula_code::DiffKind::Modified);
    let initial = win.debug_bounds("markdown-live").unwrap();
    let area = win.debug_bounds("markdown-editor").unwrap();
    assert!(area.contains(&marks[0].1.center()));
    assert!(marks[0].1.right() > initial.right());
    assert!(marks[0].1.right() < win.debug_bounds("right-file-tabs").unwrap().left());
    assert!(initial.right() <= win.debug_bounds("right-file-tabs").unwrap().left());
    let mark = marks[0].1.center();
    win.simulate_mouse_move(mark, None, Modifiers::default());
    win.run_until_parked();
    let card = win.debug_bounds("change-mark-preview").unwrap();
    assert!(area.contains(&card.center()) && card.right() < mark.x);
    assert!(
        card.contains(
            &win.debug_bounds("change-mark-new-# Note 草稿")
                .unwrap()
                .center()
        )
    );
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), "# Note 草稿".len()));
    win.simulate_click(mark, Modifiers::default());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.rendered.is_some() && s.tools.modified && s.tools.editing);
        assert_eq!(s.reader.read(cx).cursor(), 0);
        assert_eq!(s.source_changes.hovered_mark(), None);
    });
    win.simulate_keystrokes("cmd-down");
    for _ in 0..2 {
        win.simulate_keystrokes("cmd-1");
        win.run_until_parked();
        assert!(win.debug_bounds("markdown-live").unwrap().size.width > initial.size.width);
        win.simulate_keystrokes("cmd-1");
        win.run_until_parked();
        assert_eq!(
            win.debug_bounds("markdown-live").unwrap().right(),
            initial.right()
        );
    }
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    click(win, "tab-container-0");
    poll_until(&view, win, |s| s.content_loaded && s.tools.modified);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing && s.settings.right_tabs);
        assert_eq!(s.reader.read(cx).value().as_str(), "# Note 草稿");
        assert_eq!(s.reader.read(cx).cursor(), "# Note 草稿".len());
    });
    assert_eq!(std::fs::read_to_string(note).unwrap(), "# Note");
}
