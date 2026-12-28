use super::{markdown_editing::note, *};
use crate::ui::live_markdown::FRAME;
use gpui::VisualTestContext;

#[gpui::test]
fn markdown_split_source_edit_read_only_and_restore(cx: &mut TestAppContext) {
    let text = "# 预览标题\n\n正文";
    let (view, win, repo) = note(cx, text);
    click(win, "markdown-split");
    win.run_until_parked();
    let source = win.debug_bounds("markdown-split-source").unwrap();
    let preview = win.debug_bounds("markdown-split-preview").unwrap();
    assert!(preview.left() >= source.right() && source.size.width > px(100.));
    assert!(preview.contains(&win.debug_bounds("markdown-column").unwrap().center()));
    FRAME.with_borrow(|f| assert!(f.heading.is_some() && f.tasks.is_empty()));
    win.simulate_input("不应写入");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), text));
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.simulate_input("\n\n- [ ] 新任务");
    win.run_until_parked();
    let box_rect = FRAME.with_borrow(|f| f.tasks[0]);
    win.simulate_click(box_rect.center(), Modifiers::default());
    win.run_until_parked();
    let draft = format!("{text}\n\n- [ ] 新任务");
    let check = |win: &mut VisualTestContext, expected: &str| {
        win.run_until_parked();
        win.update(|_, cx| {
            let workspace = view.read(cx);
            assert!(workspace.tools.editing);
            assert_eq!(workspace.reader.read(cx).value().as_str(), expected);
        });
    };
    check(win, &draft);
    win.simulate_keystrokes("cmd-z");
    check(win, text);
    FRAME.with_borrow(|f| assert!(f.tasks.is_empty()));
    win.simulate_keystrokes("shift-cmd-z");
    check(win, &draft);
    click(win, "markdown-split");
    check(win, &draft);
    assert!(win.debug_bounds("markdown-live").is_some());
    click(win, "markdown-toggle");
    click(win, "markdown-split");
    check(win, &draft);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.tools.modified && !s.tools.saving);
    click(win, "markdown-split");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).rendered.is_none()));
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        draft
    );
}

#[gpui::test]
fn markdown_split_scroll_both_directions(cx: &mut TestAppContext) {
    let text = (0..140)
        .map(|i| format!("## 章节 {i}\n\n正文内容\n\n"))
        .collect::<String>();
    let (view, win, _repo) = note(cx, &text);
    click(win, "markdown-split");
    win.run_until_parked();
    let current_row = |win: &mut VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).visible_code_rows().unwrap().0)
    };
    let mut row = current_row(win);
    for (pane, movement) in [
        ("markdown-split-source", -400.),
        ("markdown-split-preview", -400.),
        ("markdown-split-preview", 230.),
        ("markdown-split-source", 220.),
    ] {
        let area = win.debug_bounds(pane).unwrap();
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(movement))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        let next = current_row(win);
        win.update(|_, cx| {
            let mirror = &view.read(cx).tools.split.as_ref().unwrap().reader;
            let right = mirror.read(cx).visible_code_rows().unwrap().0;
            assert!(next.abs_diff(right) <= 1, "{pane}: {next} vs {right}");
        });
        assert!(
            if movement < 0. {
                next > row
            } else {
                next < row
            },
            "{pane} {row} -> {next}"
        );
        row = next;
    }
}

#[gpui::test]
fn markdown_split_large_mirror_follows_latest_draft_and_is_released(cx: &mut TestAppContext) {
    let text = format!(
        "# 大文档\n\n{}",
        ("内容与长段落。".repeat(15) + "\n\n").repeat(150)
    );
    let (view, win, repo) = note(cx, &text);
    click(win, "markdown-split");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    for chunk in ["## 新章", "节\n\n", "- [ ] ", "最新内容"] {
        win.simulate_input(chunk);
    }
    poll_until(&view, win, |s| {
        s.tools.live_task.is_none() && s.tools.split.as_ref().is_some_and(|d| d.pending.is_none())
    });
    let expected = format!("{text}## 新章节\n\n- [ ] 最新内容");
    let mirror = win.update(|_, cx| {
        let workspace = view.read(cx);
        let reader = &workspace.tools.split.as_ref().unwrap().reader;
        assert_eq!(reader.read(cx).value().as_str(), expected);
        assert_eq!(workspace.reader.read(cx).value().as_str(), expected);
        reader.downgrade()
    });
    FRAME.with_borrow(|f| assert_eq!(f.tasks.len(), 1));
    click(win, "markdown-split");
    win.run_until_parked();
    // GPUI keeps event listeners from the last frame until the next swap.
    for _ in 0..2 {
        win.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        win.update(|w, _| w.refresh());
        win.run_until_parked();
    }
    mirror.assert_released();
    win.update(|_, cx| assert!(view.read(cx).tools.modified));
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn markdown_split_anchor_tracks_a_draft(cx: &mut TestAppContext) {
    let text = format!("[跳到章节](#结尾)\n\n{}## 结尾\n", "段落\n\n".repeat(45));
    let (view, win, _repo) = note(cx, &text);
    click(win, "source-lock");
    click(win, "markdown-split");
    win.simulate_keystrokes("cmd-up");
    win.simulate_input("# 新标题\n\n");
    win.run_until_parked();
    let link = FRAME.with_borrow(|f| f.web_link.unwrap());
    win.simulate_click(link.center(), Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        let state = view.read(cx);
        let reader = state.reader.read(cx);
        assert!(state.tools.modified && state.tools.editing);
        assert_eq!(reader.cursor(), reader.value().find("## 结尾").unwrap() + 3);
    });
}

#[gpui::test]
fn markdown_split_discard_while_parse_is_pending(cx: &mut TestAppContext) {
    let text = "# 磁盘版本\n\n- [ ] 原始任务";
    let (view, win, _repo) = note(cx, text);
    click(win, "markdown-split");
    click(win, "source-lock");
    let gate = win.update(|_, cx| view.read(cx).tools.live_parse_gate.clone());
    let paused = gate.try_lock().unwrap();
    win.simulate_keystrokes("cmd-a");
    win.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            "未保存草稿\n\n".repeat(2100),
        ))
    });
    win.simulate_keystrokes("cmd-v");
    win.run_until_parked();
    win.update(|_, cx| {
        let tools = &view.read(cx).tools;
        assert!(tools.live_task.is_some());
        assert!(tools.split.as_ref().unwrap().pending.is_some());
    });
    click(win, "source-lock");
    answer_dialog(win, "放弃修改");
    drop(paused);
    poll_until(&view, win, |s| {
        !s.tools.editing && s.tools.live_task.is_none()
    });
    win.update(|_, cx| {
        let state = view.read(cx);
        assert_eq!(state.reader.read(cx).value().as_str(), text);
        let split = state.tools.split.as_ref().unwrap();
        assert_eq!(split.reader.read(cx).value().len(), text.len());
        assert_eq!(split.reader.read(cx).value().as_str(), text);
    });
    click(win, "markdown-split");
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.tasks.len(), 1));
}
