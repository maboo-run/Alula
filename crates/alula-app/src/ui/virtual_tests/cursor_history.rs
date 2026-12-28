use super::{compare::git, symbol_hover::hit, *};
use gpui::{Entity, MouseButton, VisualTestContext};
use std::path::Path;

fn caret(view: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| view.read(cx).reader.read(cx).cursor())
}

fn place(view: &Entity<Workspace>, cx: &mut VisualTestContext, word: &str) -> usize {
    let p = hit(view, cx, word);
    cx.simulate_click(p, Modifiers::default());
    let offset = caret(view, cx);
    cx.update(|_, cx| {
        let start = view.read(cx).content.find(word).unwrap();
        assert!(
            (start..=start + word.len()).contains(&offset),
            "{word} at {offset}"
        );
    });
    offset
}

fn at(view: &Entity<Workspace>, cx: &mut VisualTestContext, path: &str, text: &str, offset: usize) {
    poll_until(view, cx, |s| {
        s.content_loaded && s.selected.as_deref() == Some(Path::new(path))
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        let input = s.reader.read(cx);
        assert_eq!(s.content, text);
        assert_eq!(
            s.reading.sources[Path::new(path)].git_path(),
            Some(Path::new(path))
        );
        assert_eq!(input.cursor(), offset);
        let row = input.cursor_position().line as usize;
        let y = px(s.viewport.row_y(false, row));
        assert!(
            y >= px(0.) && y < s.reading.bounds[0].get().size.height,
            "{row} at {y:?}"
        );
    });
}

#[gpui::test]
fn same_file_clicks_include_columns_and_branch_after_back(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    git(dir.path(), &["add", "a.go"]);
    let staged = git(dir.path(), &["show", ":a.go"]);
    let text = "package demo\n// 光标🪶 first second\nfunc third() {}\n";
    std::fs::write(dir.path().join("a.go"), text).unwrap();
    let status = || git(dir.path(), &["status", "--porcelain"]);
    let before = status();
    click(cx, "file-0");
    at(&view, cx, "a.go", text, 0);
    let first = place(&view, cx, "first");
    let second = place(&view, cx, "second");
    let third = place(&view, cx, "third");
    place(&view, cx, "third");
    click(cx, "navigate-back");
    at(&view, cx, "a.go", text, second);
    cx.simulate_keystrokes("alt-cmd-left");
    at(&view, cx, "a.go", text, first);
    click(cx, "navigate-forward");
    at(&view, cx, "a.go", text, second);
    cx.simulate_keystrokes("alt-cmd-right");
    at(&view, cx, "a.go", text, third);
    click(cx, "navigate-back");
    let branch = place(&view, cx, "demo");
    cx.simulate_keystrokes("alt-cmd-right");
    at(&view, cx, "a.go", text, branch);
    cx.simulate_keystrokes("alt-cmd-left");
    at(&view, cx, "a.go", text, second);
    let blank = hit(&view, cx, "third") + point(px(300.), px(0.));
    cx.simulate_click(blank, Modifiers::default());
    at(&view, cx, "a.go", text, text.trim_end().len());
    click(cx, "navigate-back");
    at(&view, cx, "a.go", text, second);
    assert_eq!(git(dir.path(), &["show", ":a.go"]), staged);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.go")).unwrap(),
        text
    );
    assert_eq!(status(), before);
}

#[gpui::test]
fn line_jump_starts_at_last_key_position_and_skips_selection_drag(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let text = std::fs::read_to_string(dir.path().join("a.go")).unwrap();
    click(cx, "file-0");
    at(&view, cx, "a.go", &text, 0);
    let first = place(&view, cx, "demo");
    let next = place(&view, cx, "makeReport");
    cx.simulate_keystrokes("right right");
    at(&view, cx, "a.go", &text, next + 2);
    click(cx, "navigate-back");
    at(&view, cx, "a.go", &text, next);
    cx.simulate_keystrokes("alt-cmd-right");
    at(&view, cx, "a.go", &text, next + 2);
    cx.simulate_keystrokes("cmd-l 1 enter");
    at(&view, cx, "a.go", &text, 0);
    cx.simulate_keystrokes("alt-cmd-left");
    at(&view, cx, "a.go", &text, next + 2);
    cx.simulate_keystrokes("alt-cmd-left");
    at(&view, cx, "a.go", &text, next);
    let start = hit(&view, cx, "run");
    let end = hit(&view, cx, "err");
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.update(|_, cx| assert!(!view.read(cx).reader.read(cx).code_selection().is_empty()));
    click(cx, "navigate-back");
    at(&view, cx, "a.go", &text, first);
}

#[gpui::test]
fn cursor_key_group_expires_and_a_round_trip_leaves_no_stop(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let text = std::fs::read_to_string(dir.path().join("a.go")).unwrap();
    click(cx, "file-0");
    at(&view, cx, "a.go", &text, 0);
    let start = place(&view, cx, "makeReport");
    cx.simulate_keystrokes("right right");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(601));
    cx.simulate_keystrokes("right");
    at(&view, cx, "a.go", &text, start + 3);
    cx.simulate_keystrokes("alt-cmd-left");
    at(&view, cx, "a.go", &text, start + 2);
    cx.simulate_keystrokes("left right");
    at(&view, cx, "a.go", &text, start + 2);
    cx.simulate_keystrokes("alt-cmd-left");
    at(&view, cx, "a.go", &text, start);
}

#[gpui::test]
fn history_restores_hidden_caret_while_tabs_keep_scroll(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let text = format!(
        "package demo\nfunc origin() {{}}\n{}",
        "// padding\n".repeat(150)
    );
    std::fs::write(dir.path().join("a.go"), &text).unwrap();
    let other = std::fs::read_to_string(dir.path().join("b.go")).unwrap();
    let status = || git(dir.path(), &["status", "--porcelain"]);
    let before = status();
    click(cx, "file-0");
    at(&view, cx, "a.go", &text, 0);
    let origin = place(&view, cx, "origin");
    let scroll = |cx: &mut VisualTestContext| {
        let pane = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
        cx.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-1600.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(caret(&view, cx), origin);
        cx.update(|_, cx| assert!(view.read(cx).viewport.row_y(false, 1) < 0.));
    };
    scroll(cx);
    click(cx, "file-1");
    at(&view, cx, "b.go", &other, 0);
    click(cx, "navigate-back");
    at(&view, cx, "a.go", &text, origin);
    scroll(cx);
    cx.simulate_keystrokes("alt-cmd-right");
    at(&view, cx, "b.go", &other, 0);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == text);
    cx.update(|_, cx| assert!(view.read(cx).viewport.row_y(false, 1) < 0.));
    assert_eq!(status(), before);
}
