use super::{markdown_editing::note, reader::drag_scrollbar, *};
use gpui::{Bounds, Entity, Pixels, VisualTestContext};

#[track_caller]
fn track(win: &mut VisualTestContext, pane: &'static str) -> Bounds<Pixels> {
    win.run_until_parked();
    let outer = win.debug_bounds(pane).unwrap();
    let bar = win
        .debug_bounds("markdown-scrollbar")
        .expect("vertical Markdown scrollbar");
    assert!(
        (bar.right() - outer.right()).abs() < px(1.),
        "{outer:?} {bar:?}"
    );
    assert!(bar.size.width >= px(14.) && bar.size.height > outer.size.height - px(50.));
    bar
}

#[gpui::test]
fn markdown_scrollbar_search_preview_does_not_move_the_open_document(cx: &mut TestAppContext) {
    use crate::ui::media::HEADING;
    let text = format!("# 开始\n\n{}## 末尾", "一段文字\n\n".repeat(120));
    let (view, win, _repo) = note(cx, &text);
    HEADING.set(None);
    click(win, "search-project");
    win.simulate_input("writing.md");
    win.run_until_parked();
    win.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    poll_until(&view, win, |s| {
        s.lookup.markdown.is_some() && HEADING.get().is_some()
    });
    let pane = win.debug_bounds("search-markdown").unwrap();
    let bar = win.debug_bounds("search-markdown-scrollbar").unwrap();
    assert_eq!(bar.right(), pane.right());
    HEADING.set(None);
    drag_scrollbar(win, bar, false);
    assert_eq!(HEADING.get().map(|p| p.0), Some(2));
    HEADING.set(None);
    drag_scrollbar(win, bar, true);
    assert_eq!(HEADING.get().map(|p| p.0), Some(1));
    win.simulate_event(ScrollWheelEvent {
        position: bar.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    win.simulate_keystrokes("escape");
    win.run_until_parked();
    assert_eq!(position(&view, win).0, px(0.));
}

#[gpui::test]
fn markdown_scrollbar_remeasures_when_details_open_and_close(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let sample = std::env::var_os("ALULA_MARKDOWN_BENCH").is_some();
    let raw = format!(
        "<details>\n<summary>日期示例</summary>\n\n{}\n</details>\n\n尾段",
        // Adjacent blocks add inter-paragraph gaps. These must disappear
        // along with the hidden text when the disclosure is closed.
        if sample {
            format!("## 标题\n{}", "正文\n".repeat(19)).repeat(1000)
        } else {
            "## 展开后可见\n".repeat(160)
        }
    );
    let (view, win, _repo) = note(cx, &raw);
    poll_until(&view, win, |s| {
        s.tools.live_task.is_none() && s.tools.live.is_some()
    });
    let toggle = |win: &mut VisualTestContext| {
        let p = FRAME.with_borrow(|f| f.disclosures[0].0.center());
        win.simulate_click(p, Modifiers::default());
        win.run_until_parked();
    };
    let short = |win: &mut VisualTestContext| {
        win.update(|_, cx| assert!(view.read(cx).reader.read(cx).vertical_scrollbar().is_none()));
    };
    short(win);
    if sample {
        for round in 0..6 {
            let start = std::time::Instant::now();
            toggle(win);
            track(win, "markdown");
            toggle(win);
            short(win);
            eprintln!("toggle pair {round} {:?}", start.elapsed());
            #[cfg(target_os = "macos")]
            memory_sample("collapsed", std::process::id());
        }
    }
    toggle(win);
    let bar = track(win, "markdown");
    drag_scrollbar(win, bar, false);
    assert!(position(&view, win).1);
    drag_scrollbar(win, bar, true);
    toggle(win);
    short(win);
    assert_eq!(position(&view, win), (px(0.), false));
    toggle(win);
    let bar = track(win, "markdown");
    drag_scrollbar(win, bar, false);
    assert!(position(&view, win).1);
}

fn position(view: &Entity<Workspace>, win: &mut VisualTestContext) -> (Pixels, bool) {
    win.update(|_, cx| {
        let s = view.read(cx);
        let input = s
            .tools
            .split
            .as_ref()
            .map_or(&s.reader, |p| &p.reader)
            .read(cx);
        (input.scroll_top(), input.viewport_rows().unwrap().1)
    })
}

#[gpui::test]
fn markdown_scrollbar_tracks_rendered_height_without_moving_selection(cx: &mut TestAppContext) {
    let text = format!(
        "# 日期\n\n{}末段",
        "## 章节\n\n- 日期\n  - 说明\n\n".repeat(55)
    );
    let (view, win, repo) = note(cx, &text);
    let bar = track(win, "markdown");
    let column = win.debug_bounds("markdown-column").unwrap();
    assert!(bar.left() > column.right());
    assert_eq!(bar.size.height, column.size.height);
    drag_scrollbar(win, bar, false);
    assert!(position(&view, win).1);
    drag_scrollbar(win, bar, true);
    assert_eq!(position(&view, win).0, px(0.));
    for p in [
        bar.center(),
        column.center(),
        point(column.left() - px(10.), column.center().y),
    ] {
        let old = position(&view, win).0;
        win.simulate_event(ScrollWheelEvent {
            position: p,
            delta: ScrollDelta::Pixels(point(px(0.), px(-75.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        assert_eq!(position(&view, win).0, old + px(75.));
    }
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up shift-down");
    let selected = win.update(|_, cx| view.read(cx).reader.read(cx).code_selection());
    assert!(!selected.is_empty());
    let bar = track(win, "markdown-editor");
    win.simulate_click(bar.center(), Modifiers::default());
    win.run_until_parked();
    assert!(position(&view, win).0 > bar.size.height);
    win.simulate_keystrokes("cmd-up");
    win.simulate_keystrokes("shift-down");
    drag_scrollbar(win, bar, false);
    assert!(position(&view, win).1);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).code_selection(), selected);
        assert!(!s.tools.modified);
    });
    drag_scrollbar(win, bar, true);
    assert_eq!(position(&view, win).0, px(0.));
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    super::reader::resize_scroll_panes(win, 960.);
    let bar = track(win, "markdown-editor");
    drag_scrollbar(win, bar, false);
    assert!(position(&view, win).1);
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    let bar = track(win, "markdown");
    assert_eq!(position(&view, win).0, px(0.));
    drag_scrollbar(win, bar, false);
    assert!(position(&view, win).1);
    drag_scrollbar(win, bar, true);
    assert_eq!(position(&view, win).0, px(0.));
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn markdown_scrollbar_appears_after_overflow_and_drives_split(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, "短文");
    assert!(win.debug_bounds("markdown-scrollbar").is_none());
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            "\n\n## 标题\n\n内容".repeat(90),
        ))
    });
    win.simulate_keystrokes("cmd-v");
    let bar = track(win, "markdown-editor");
    drag_scrollbar(win, bar, true);
    assert_eq!(position(&view, win).0, px(0.));
    click(win, "markdown-split");
    let right = track(win, "markdown-split-preview");
    let left = win.debug_bounds("input-scrollbar").unwrap();
    assert!(left.right() <= right.left());
    drag_scrollbar(win, right, false);
    assert!(position(&view, win).1);
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).viewport_rows().unwrap().1));
    drag_scrollbar(win, right, true);
    assert_eq!(position(&view, win).0, px(0.));
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).scroll_top(), px(0.)));
    click(win, "markdown-split");
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "短文"));
    assert_eq!(position(&view, win), (px(0.), false));
}
