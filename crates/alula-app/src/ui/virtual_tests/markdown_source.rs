use super::*;

#[gpui::test]
fn markdown_source_wraps_by_default_without_changing_code(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!("# 文档\n\n{}\n\n下一行\n", "中文长段落，".repeat(80));
    let path = repo.path().join("notes.MD");
    std::fs::write(&path, &text).unwrap();
    std::fs::write(repo.path().join("a.go"), format!("// {text}")).unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| s.rendered.is_some());
    click(win, "markdown-toggle");
    let wrapped = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.rendered.is_none());
            let input = s.reader.read(cx);
            let starts = input.code_row_starts();
            starts.len() > 3 && starts[3] - starts[2] > 1
        })
    };
    assert!(wrapped(win));
    win.update(|_, cx| assert_eq!(view.read(cx).scope(), "markdown"));
    let center = win.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    let pan = |win: &mut gpui::VisualTestContext| {
        win.simulate_event(ScrollWheelEvent {
            position: center,
            delta: ScrollDelta::Pixels(point(px(-90.), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.update(|_, cx| view.read(cx).viewport.x[0].get())
    };
    win.simulate_click(center, Modifiers::default());
    assert_eq!(pan(win), 0.);
    click(win, "wrap-code");
    assert!(!wrapped(win));
    assert!(pan(win) > 0.);
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    assert!(!wrapped(win));
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    assert!(wrapped(win));
    assert_eq!(pan(win), 0.);
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).reading.tabs.paths().is_empty()));
    click(win, "file-0");
    poll_until(&view, win, |s| s.content.starts_with("//"));
    assert!(!wrapped(win));
    click(win, "file-2");
    poll_until(&view, win, |s| s.content == text && s.rendered.is_some());
    click(win, "markdown-toggle");
    assert!(wrapped(win));
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), text));
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
}

#[gpui::test]
fn unsaved_dot_has_space_before_git_status(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_input("draft");
    win.run_until_parked();
    let dot = win.debug_bounds("dirty-file-dot-0").unwrap();
    let mark = win.debug_bounds("git-file-mark-0").unwrap();
    assert!(mark.left() - dot.right() >= px(4.), "{dot:?} {mark:?}");
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.source_dirty(s.selected.as_deref().unwrap()));
    });
    assert_eq!(win.debug_bounds("git-file-mark-0"), Some(mark));
}
