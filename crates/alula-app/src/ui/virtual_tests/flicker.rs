use super::*;
use gpui::EntityInputHandler;
use std::{path::Path, time::Duration};

#[gpui::test]
fn same_source_jumps_keep_the_reader(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let code = format!(
        "package demo\nfunc run() {{ report() }}\nfunc again() {{ report() }}\n{}func report() {{}}\n",
        "// next\n".repeat(72)
    );
    std::fs::write(dir.path().join("a.go"), &code).unwrap();
    let git_status = || {
        let result = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert!(result.status.success());
        result.stdout
    };
    let before = git_status();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 3);
    let key = cx.update(|_, cx| view.read(cx).session.key());
    let overview = cx.update(|_, cx| view.read(cx).reading.overview.clone().unwrap());
    let verify = |cx: &mut gpui::VisualTestContext, offset| {
        poll_until(&view, cx, |s| {
            assert!(s.content_loaded && s.content == code);
            assert!(
                s.session.accepts(&key),
                "in-flight outline or blame discarded"
            );
            assert!(Arc::ptr_eq(&overview, s.reading.overview.as_ref().unwrap()));
            assert_eq!(s.selected.as_deref(), Some(Path::new("a.go")));
            s.session.offset() == offset && s.reading.candidates.is_none()
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            let cursor = s.reader.read(cx);
            assert_eq!(cursor.cursor(), offset);
            let y = s
                .viewport
                .row_y(false, cursor.cursor_position().line as usize);
            assert!((0.0..f32::from(s.reading.bounds[0].get().size.height)).contains(&y));
        });
    };
    let jump = |cx: &mut gpui::VisualTestContext, preview: bool| {
        let p = cx.update(|w, cx| {
            let s = view.read(cx);
            let bounds = s.reading.bounds[usize::from(preview)].get();
            let input = if preview { &s.preview } else { &s.reader }.clone();
            let i = code.find("report").unwrap() + 2;
            input
                .update(cx, |r, cx| r.bounds_for_range(i..i, bounds, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        });
        let modifiers = Modifiers {
            platform: true,
            ..Default::default()
        };
        cx.simulate_mouse_down(p, gpui::MouseButton::Left, modifiers);
        // Navigation starts on mouse-up and may finish within that same turn.
        // Capture the actual origin before the worker can move the cursor.
        let origin = cx.update(|_, cx| {
            let s = view.read(cx);
            let input = if preview { &s.preview } else { &s.reader };
            input.read(cx).cursor()
        });
        let start = code.find("report").unwrap();
        assert!((start..start + "report".len()).contains(&origin));
        cx.simulate_mouse_up(p, gpui::MouseButton::Left, modifiers);
        origin
    };
    cx.simulate_keystrokes("cmd-l");
    cx.simulate_input("3");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.viewport.first_visible(), 0);
        assert_eq!(s.reader.read(cx).cursor_position().line, 2);
    });
    let definition = code.rfind("report").unwrap();
    let origin = jump(cx, false);
    verify(cx, definition);
    for _ in 0..2 {
        cx.simulate_keystrokes("alt-cmd-left");
        verify(cx, origin);
        cx.simulate_keystrokes("alt-cmd-right");
        verify(cx, definition);
    }
    cx.simulate_keystrokes("alt-f7");
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    let second = cx.update(|_, cx| {
        view.read(cx).reading.candidates.as_ref().unwrap().targets[1]
            .position
            .offset(&code)
            .unwrap()
    });
    cx.simulate_keystrokes("down enter");
    verify(cx, second);
    click(cx, "outline-0");
    verify(cx, code.find("run").unwrap());

    click(cx, "search-project");
    cx.simulate_input("a.go");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    jump(cx, true);
    let preview_at = |cx: &mut gpui::VisualTestContext, row| {
        poll_until(&view, cx, |s| {
            let preview = s.reading.preview.as_ref().expect("preview disappeared");
            preview.position.row == row && s.lookup.pending_preview.is_none()
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.viewport.row_y(true, row) >= 0.);
            assert_eq!(s.preview.read(cx).cursor_position().line, row as u32);
        });
    };
    preview_at(cx, 75);
    cx.simulate_keystrokes("alt-cmd-left");
    preview_at(cx, 1);
    cx.simulate_keystrokes("alt-cmd-right");
    preview_at(cx, 75);
    cx.simulate_keystrokes("enter");
    verify(cx, definition);
    click(cx, "search-project");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("report");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| {
        s.reading.preview.is_some() && s.search_hits.len() >= 2
    });
    let next = cx.update(|_, cx| {
        let hit = &view.read(cx).search_hits[1];
        super::super::navigation::Position::from_search(&code, hit.line, hit.column)
            .unwrap()
            .offset(&code)
            .unwrap()
    });
    cx.simulate_keystrokes("down enter");
    verify(cx, next);
    assert_eq!(git_status(), before);

    click(cx, "outline-2");
    verify(cx, definition);
    cx.simulate_keystrokes("alt-f7");
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    std::fs::write(dir.path().join("a.go"), "package changed\n").unwrap();
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.status.contains("源码已修改"));
    verify(cx, definition);
}

#[gpui::test]
fn visible_matches_keep_horizontal_scroll(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let code = format!("// {}target {}\n", "a".repeat(60), "b".repeat(190)).repeat(3);
    std::fs::write(dir.path().join("a.go"), &code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let pane = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(-150.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    let pan =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| view.read(cx).viewport.x[0].get());
    assert_eq!(pan(cx), 150.);
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("target");
    cx.simulate_keystrokes("cmd-g");
    cx.run_until_parked();
    assert_eq!(pan(cx), 150.);
    cx.simulate_keystrokes("escape cmd-l");
    cx.simulate_input("1");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(pan(cx), 0.);
}

#[gpui::test]
fn markdown_switch_has_no_loading_flash(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let note = dir.path().join("one.MD");
    std::fs::write(&note, "# One").unwrap();
    std::fs::write(dir.path().join("two.markdown"), "# Two").unwrap();
    cx.update(|_, cx| view.update(cx, |s, _| s.settings.preview_on_click = false));
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 4);

    // Draw the intermediate frame before poll_until accepts the worker reply.
    let switch = |cx: &mut gpui::VisualTestContext, id, name: &str| {
        click(cx, id);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.selected.as_deref(), Some(Path::new(name)));
            assert!(!s.content_loaded && s.content.is_empty() && s.rendered.is_none());
            assert!(!s.status.contains("正在加载"), "{}", s.status);
        });
        assert!(cx.debug_bounds("file-loading").is_none());
    };
    switch(cx, "file-2", "one.MD");
    poll_until(&view, cx, |s| s.content == "# One" && s.rendered.is_some());
    click(cx, "markdown-toggle");
    switch(cx, "file-3", "two.markdown");
    poll_until(&view, cx, |s| s.content == "# Two" && s.rendered.is_some());
    click(cx, "source-lock");
    cx.simulate_input("草稿");
    poll_until(&view, cx, |s| s.tools.modified);
    let draft = cx.update(|_, cx| view.read(cx).reader.read(cx).value());

    switch(cx, "tab-container-0", "one.MD");
    switch(cx, "tab-container-1", "two.markdown");
    poll_until(&view, cx, |s| s.tools.modified && s.tools.editing);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value(), draft));
    switch(cx, "tab-container-0", "one.MD");
    poll_until(&view, cx, |s| s.content == "# One" && s.rendered.is_none());
    switch(cx, "tab-container-1", "two.markdown");
    poll_until(&view, cx, |s| s.tools.modified);
    std::fs::write(&note, [0xff, 0xfe]).unwrap();
    switch(cx, "tab-container-0", "one.MD");
    poll_until(&view, cx, |s| s.load_error.is_some());
    assert!(cx.debug_bounds("file-load-error").is_some());
    std::fs::write(&note, "# Recovered").unwrap();
    switch(cx, "file-2", "one.MD");
    poll_until(&view, cx, |s| {
        s.content == "# Recovered" && s.load_error.is_none()
    });
    click(cx, "file-0");
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-loading").is_some());
    poll_until(&view, cx, |s| s.content.starts_with("package demo"));
}

#[gpui::test]
fn markdown_search_switch_keeps_the_target_title(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    for name in ["chapter-a.md", "chapter-b.markdown"] {
        std::fs::write(dir.path().join(name), format!("# {name}")).unwrap();
    }
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 4);
    click(cx, "search-project");
    cx.simulate_input("chapter-");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| {
        s.lookup.path_hits == 2 && s.lookup.markdown.is_some()
    });
    for (key, index) in [("down", 1), ("up", 0)] {
        let preview = hold_worker_wake(&view, cx, |cx| cx.simulate_keystrokes(key));
        let name = cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.reading.hit, index);
            assert!(s.reading.preview.is_none() && s.lookup.markdown.is_none());
            let name = s.search_hits[index].path.display().to_string();
            assert!(
                s.preview_title().starts_with(&name),
                "{}",
                s.preview_title()
            );
            name
        });
        preview.try_send(()).unwrap();
        poll_until(&view, cx, |s| {
            s.lookup
                .markdown
                .as_ref()
                .is_some_and(|t| t.contains(&name))
        });
        assert!(cx.debug_bounds("search-markdown").is_some());
    }
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.rendered.is_some()
    });
}

#[gpui::test]
fn navigation_context_preserves_visible_rows(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let code = (0..300)
        .map(|i| format!("// line {i}\n"))
        .collect::<String>();
    std::fs::write(dir.path().join("a.go"), &code).unwrap();
    double_click(cx, "file-0");
    poll_until(&view, cx, |s| s.content == code);
    let goto = |cx: &mut gpui::VisualTestContext, line: u32| {
        cx.simulate_keystrokes("cmd-l");
        cx.simulate_input(&line.to_string());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.reader.read(cx).cursor_position().line, line - 1);
            let pane = f32::from(s.reading.bounds[0].get().size.height);
            (
                s.viewport.row_y(false, line as usize - 1),
                pane,
                s.viewport.row_height(),
            )
        })
    };
    let (y, pane, h) = goto(cx, 151);
    assert!((y - pane / 3.).abs() < h, "y={y}, pane={pane}");
    assert!((goto(cx, 154).0 - y - 3. * h).abs() < 0.5);
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("makeReport"));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content == code);
    cx.update(|_, cx| assert!((view.read(cx).viewport.row_y(false, 150) - y).abs() < 0.5));
    let position = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-539.5))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    let scrolled = cx.update(|_, cx| view.read(cx).viewport.row_y(false, 180));
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("makeReport"));
    click(cx, "tab-container-0");
    poll_until(&view, cx, |s| s.content == code);
    cx.update(|_, cx| assert!((view.read(cx).viewport.row_y(false, 180) - scrolled).abs() < 0.5));
    assert!((goto(cx, 65).0 - pane / 3.).abs() < h);
    assert!(goto(cx, 300).0 + h <= pane);
}

#[gpui::test]
fn changes_bulk_and_line_actions(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let repo = alula_core::Repository::open(dir.path()).unwrap();
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    click(cx, "check-all-files");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(!view.read(cx).busy && view.read(cx).change_counts().1 == 0));
    click(cx, "stage-checked");
    poll_until(&view, cx, |s| !s.busy && s.change_counts().1 == 2);
    assert!(repo.status().unwrap().iter().all(|c| c.index == 'A'));
    cx.update(|_, cx| assert_eq!(view.read(cx).sidebar_review.checked.len(), 2));
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    click(cx, "read-change-0");
    poll_until(&view, cx, |s| s.content_loaded && s.staged);
    click(cx, "stage-current");
    poll_until(&view, cx, |s| {
        !s.busy && s.content_loaded && s.change_counts() == (1, 1)
    });
    // The remaining staged file follows the working group.
    click(cx, "read-change-1");
    poll_until(&view, cx, |s| s.content_loaded && s.staged);
    click(cx, "stage-current");
    poll_until(&view, cx, |s| {
        !s.busy && s.change_counts().1 == 0 && s.content_loaded
    });
    assert!(repo.status().unwrap().iter().all(|c| c.untracked()));
    click(cx, "read-change-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    click(cx, "cell-1-1");
    cx.simulate_keystrokes("cmd-c");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "package demo"
        )
    });
    let position = cx.debug_bounds("cell-1-2").unwrap().center();
    cx.simulate_mouse_down(position, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(position, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down down down down enter");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "func run() { a, err := makeReport(42) }"
        )
    });
    double_click(cx, "cell-1-2");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 1));
}

fn double_click(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let position = cx.debug_bounds(id).unwrap().center();
    cx.simulate_event(gpui::MouseDownEvent {
        position,
        click_count: 2,
        button: gpui::MouseButton::Left,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position,
        click_count: 2,
        button: gpui::MouseButton::Left,
        ..Default::default()
    });
}
