use super::*;

#[gpui::test]
fn reader_controls_are_independent(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    for args in [
        vec!["add", "a.go"],
        vec![
            "-c",
            "core.hooksPath=.git/hooks",
            "-c",
            "user.name=Reader",
            "-c",
            "user.email=reader@example.invalid",
            "commit",
            "-qm",
            "init",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    toggle_source_blame(cx);
    toggle_source_blame(cx);
    cx.update(|_, cx| assert!(!view.read(cx).tools.blame_enabled));
    let lock = cx.debug_bounds("source-lock").unwrap();
    let small = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    toggle_source_blame(cx);
    poll_until(&view, cx, |s| s.annotations.is_some());
    assert!(cx.update(|_, cx| view.read(cx).status.is_empty()));
    let gutter = cx.debug_bounds("source-gutter").unwrap();
    assert!(gutter.size.width > px(45.));
    cx.simulate_click(gutter.center(), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Code));
    click(cx, "toggle-minimap");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.settings.hide_minimap);
        assert!(s.annotations.is_some());
        assert!(s.reading.bounds[0].get().right() > small.right());
    });
    click(cx, "toggle-minimap");
    click(cx, "expand-reader");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.reading_expanded && s.annotations.is_some());
        assert!(!s.settings.hide_minimap);
    });
    click(cx, "expand-reader");
    // A sidebar hidden before expansion must also open in one action.
    click(cx, "sidebar-toggle");
    click(cx, "expand-reader");
    cx.simulate_keystrokes("cmd-1");
    cx.run_until_parked();
    assert!(cx.debug_bounds("sidebar-pane").is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.reading_expanded && !s.settings.sidebar_collapsed);
        assert!(s.annotations.is_some());
    });
    click(cx, "status-line");
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::GoLine));
    cx.simulate_keystrokes("escape");
    assert_eq!(cx.debug_bounds("source-lock").unwrap(), lock);
    click(cx, "source-lock");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing && s.annotations.is_some());
    });
    toggle_source_blame(cx);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing && s.annotations.is_none());
        assert!(s.status.is_empty());
    });
    toggle_source_blame(cx);
    poll_until(&view, cx, |s| s.annotations.is_some());
    let area = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    cx.simulate_click(area.origin + point(px(35.), px(15.)), Modifiers::default());
    cx.simulate_input("x");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified && s.tools.blame_enabled && s.annotations.is_none());
    });
    cx.simulate_keystrokes("cmd-z");
    poll_until(&view, cx, |s| !s.tools.modified && s.annotations.is_some());
    cx.simulate_input("x");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.tools.modified && s.annotations.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.annotations
                .as_ref()
                .unwrap()
                .rows
                .get(0)
                .unwrap()
                .uncommitted
        );
        assert!(s.tools.editing);
    });
    click(cx, "source-lock");
    toggle_source_blame(cx);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.editing && s.annotations.is_none());
        assert!(s.status.is_empty());
    });
    toggle_source_blame(cx);
    click(cx, "close-tab-0");
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.blame_enabled && s.annotations.is_none());
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    toggle_source_blame(cx);
    poll_until(&view, cx, |s| s.annotations.is_some());
}

#[gpui::test]
fn reader_last_row_stays_at_bottom(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    std::fs::write(dir.path().join("a.go"), "// next\n".repeat(179) + "// last").unwrap();
    std::fs::write(dir.path().join("b.go"), "// short\n".repeat(30)).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    for delta in [-9999., -9999., 18.5, -50.] {
        let pane = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
        cx.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            let bottom = s.viewport.row_y(false, 179) + s.viewport.row_height();
            let gap = f32::from(pane.size.height) - bottom;
            assert!(
                (gap - (8. - delta.max(0.))).abs() < 0.5,
                "gap {gap} delta {delta}"
            );
            assert_eq!(s.reader.read(cx).cursor(), 0);
        });
    }
    cx.simulate_resize(size(px(1200.), px(1010.)));
    cx.run_until_parked();
    let pane = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    cx.simulate_click(
        point(pane.left() + px(120.), pane.bottom() - px(18.)),
        Modifiers::default(),
    );
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 179);
        let bottom = s.viewport.row_y(false, 179) + s.viewport.row_height();
        assert!((f32::from(pane.size.height) - bottom - 8.).abs() < 0.5);
    });
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("// short"));
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Lines(point(0., -24.)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).viewport.first_visible(), 0));
}

#[gpui::test]
fn reader_deep_scroll_preserves_visual_rows_and_selection(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let dir = test_repo(&view, win);
    let text = format!(
        "package demo\n{}func run() {{\n{} }}\n// {}\nvar target = 42\n{}",
        "// 中文\n".repeat(4095),
        "  work()\n".repeat(80),
        "wide ".repeat(100),
        "// tail\n".repeat(90)
    );
    std::fs::write(dir.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&4096));
    let height = win.update(|_, cx| view.read(cx).viewport.row_height());
    let scroll = |win: &mut gpui::VisualTestContext, dy| {
        let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        win.update(|_, cx| {
            let r = view.read(cx).reader.read(cx);
            let (top, h, viewport) = r.code_viewport();
            let starts = r.code_row_starts();
            let y = |row: usize| h * starts.get(row).copied().unwrap_or(row) as f32 - top;
            let (first, edges) = r.visible_code_rows().unwrap();
            // Keep the previous overscan row, including at an exact line boundary.
            assert!(first > 4000 && y(first + 1) < px(0.) && y(first + 2) >= px(0.));
            for (i, edge) in edges.iter().enumerate() {
                assert!((*edge - y(first + i)).abs() < px(0.5));
            }
            let end = first + edges.len() - 1;
            assert!(y(end - 1) < viewport && y(end) >= viewport);
        });
    };
    let revision = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).code_row_revision())
    };
    scroll(win, -4092. * height);
    assert_eq!(revision(win), 0);
    scroll(win, -0.5);
    click(win, "fold-row-4096");
    let folded = revision(win);
    assert_ne!(folded, 0);
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    let wrapped = revision(win);
    assert_ne!(wrapped, folded);
    scroll(win, -6.5 * height);
    scroll(win, 5. * height);
    assert_eq!(revision(win), wrapped);
    let target = win.update(|_, cx| {
        let s = view.read(cx);
        let r = s.reader.read(cx);
        let starts = r.code_row_starts();
        assert_eq!(starts[4097], starts[4178]);
        assert!(starts[4179] > starts[4178] + 1);
        let pane = s.reading.bounds[0].get();
        let y = s.viewport.row_y(false, 4179);
        pane.origin + point(px(1.), px(y + height * 0.5))
    });
    win.simulate_click(target, Modifiers::default());
    win.simulate_keystrokes("shift-right shift-right shift-right");
    win.run_until_parked();
    let at = text.find("var target").unwrap();
    let check_selection = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            let r = view.read(cx).reader.read(cx);
            assert_eq!(r.code_selection(), at..at + 3);
            assert!((r.caret_bounds().unwrap().center().y - target.y).abs() < px(1.));
        });
    };
    check_selection(win);
    scroll(win, -40. * height);
    scroll(win, 40. * height);
    check_selection(win);
}

#[gpui::test]
fn reader_rewrap_after_edit_preserves_crlf_and_final_empty_row(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let dir = test_repo(&view, win);
    let path = dir.path().join("a.go");
    let text = format!("// {}\r\n\r\nvar target = 1\r\n", "字🦀ab ".repeat(80));
    std::fs::write(&path, &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-l 3 enter");
    win.simulate_input("// 注释🦀\n");
    let edited = text.replace("var target", "// 注释🦀\nvar target");
    for wrapped in [true, false, true] {
        win.simulate_keystrokes("alt-z");
        win.run_until_parked();
        win.update(|_, cx| {
            let r = view.read(cx).reader.read(cx);
            assert_eq!(r.value().as_ref(), edited);
            assert_eq!(r.cursor(), edited.find("var target").unwrap());
            let (first, edges) = r.visible_code_rows().unwrap();
            assert_eq!((first, edges.len()), (0, 6));
            assert_eq!(edges[1] - edges[0] > r.code_viewport().1, wrapped);
            assert!(!r.code_match_bounds(3, 0..3).is_empty());
        });
    }
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    win.update(|_, cx| {
        let r = view.read(cx).reader.read(cx);
        assert_eq!(r.value().as_ref(), text);
        assert_eq!(r.code_row_starts().len(), 5);
        assert!(!r.code_match_bounds(2, 0..3).is_empty());
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
}

#[gpui::test]
fn vertical_scrollbar_stays_at_edge_when_panning_inline_commit(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let text = format!("{}\n{}", "value ".repeat(7), "next\n".repeat(180));
    std::fs::write(root.join("b.txt"), &text).unwrap();
    git(&root, &["commit", "-qam", &"详细的提交说明 ".repeat(12)]);
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1200.), px(720.)));
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.project_ready() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.viewport.note.get().is_some());
    let pane = win.update(|_, cx| {
        let s = view.read(cx);
        let pane = s.reading.bounds[0].get();
        // Only the inline commit, not the source itself, needs horizontal scrolling.
        assert!(px(s.viewport.width(0, s.settings.font_size)) < pane.size.width);
        pane
    });
    let check = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        let track = win.debug_bounds("input-scrollbar").unwrap();
        win.update(|_, cx| {
            let s = view.read(cx);
            let edge = s.reading.bounds[0].get().right();
            assert!(
                track.right() >= edge - px(0.5),
                "{track:?} short of {edge:?}"
            );
            (s.viewport.x[0].get(), s.reader.read(cx).scroll_top())
        })
    };
    let pan = |win: &mut gpui::VisualTestContext, dx| {
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        check(win)
    };
    assert_eq!(check(win), (0., px(0.)));
    assert_eq!(pan(win, -42.), (42., px(0.)));
    // A partially visible commit must leave the right edge free for dragging.
    let tip = win.debug_bounds("inline-author").unwrap();
    assert!(tip.right() <= pane.right() - px(16.));
    drag_scrollbar(win, pane, false);
    assert!(check(win).1 > pane.size.height);
    drag_scrollbar(win, pane, true);
    assert_eq!(check(win), (42., px(0.)));
    assert_eq!(pan(win, 16.), (26., px(0.)));
    let (end, top) = pan(win, -9999.);
    assert!(end > 64. && top == px(0.));
    drag_scrollbar(win, pane, false);
    let (x, bottom) = check(win);
    assert_eq!(x, end);
    assert!(bottom > pane.size.height);
    win.update(|_, cx| assert!(view.read(cx).viewport.note.get().is_none()));
    win.simulate_resize(size(px(1360.), px(720.)));
    assert_eq!(check(win), (end, bottom));
    let wider = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    drag_scrollbar(win, wider, true);
    assert_eq!(check(win).1, px(0.));
    assert_eq!(pan(win, 9999.), (0., px(0.)));
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn scrollbar_at_file_end(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let xml = std::env::var_os("ALULA_SPRING")
        .map(|root| {
            std::fs::read_to_string(std::path::PathBuf::from(root).join("pom.xml")).unwrap()
        })
        .unwrap_or_else(|| {
            "<project>\n".to_owned() + &"  <name>example</name>\n".repeat(49) + "</project>\n"
        });
    let dir = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    let wide = format!("{}\n{}", "x".repeat(500), "line\n".repeat(199));
    std::fs::write(dir.path().join("pom.xml"), &xml).unwrap();
    std::fs::write(dir.path().join("wide.rs"), &wide).unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(dir.path().canonicalize().unwrap(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);

    let check = |cx: &mut gpui::VisualTestContext, preview: bool, text: &str| {
        let pane = cx.update(|_, cx| view.read(cx).reading.bounds[usize::from(preview)].get());
        let rows = text.split('\n').count();
        let wheel = |cx: &mut gpui::VisualTestContext, dx, dy| {
            cx.simulate_event(ScrollWheelEvent {
                position: pane.center(),
                delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                touch_phase: TouchPhase::Started,
                ..Default::default()
            });
            cx.run_until_parked();
        };
        if text == wide {
            wheel(cx, -130., 0.);
        }
        wheel(cx, 0., -99999.);
        let bottom = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let s = view.read(cx);
                let gap = f32::from(pane.size.height) - s.viewport.row_y(preview, rows);
                assert!(
                    (gap - 8.).abs() < 0.5,
                    "bottom gap {gap} in {rows} rows, preview {preview}"
                );
            })
        };
        bottom(cx);
        drag_scrollbar(cx, pane, true);
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(
                (s.viewport.row_y(preview, 0) - 8.).abs() < 0.5,
                "bottom of scrollbar not draggable, {rows} rows, preview {preview}"
            );
        });
        drag_scrollbar(cx, pane, false);
        bottom(cx);
    };
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == xml);
    check(cx, false, &xml);
    click(cx, "toggle-minimap");
    click(cx, "source-lock");
    check(cx, false, &xml);
    click(cx, "source-lock");
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content_loaded && s.content == wide);
    check(cx, false, &wide);
    click(cx, "search-project");
    cx.simulate_input("pom.xml");
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(180));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    check(cx, true, &xml);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.content == wide && !s.tools.modified && s.reader.read(cx).cursor() == 0);
    });
}

// The resizable sidebar measures the new window first. Take the track
// position from the next frame, once the panels have adjusted their widths.
pub(super) fn resize_scroll_panes(win: &mut gpui::VisualTestContext, width: f32) {
    win.simulate_resize(size(px(width), px(900.)));
    win.run_until_parked();
    win.update(|w, _| w.refresh());
    win.run_until_parked();
}

// If the bottom of the track is empty, pressing there jumps instead of
// grabbing the thumb. The following drag then fails to return to row 1.
pub(super) fn drag_scrollbar(
    cx: &mut gpui::VisualTestContext,
    pane: gpui::Bounds<gpui::Pixels>,
    up: bool,
) {
    let x = pane.right() - px(7.);
    let (start, end) = if up {
        (pane.bottom() - px(12.), pane.top() + px(2.))
    } else {
        (pane.top() + px(12.), pane.bottom() - px(2.))
    };
    let p = point(x, start);
    cx.simulate_mouse_move(p, None, Modifiers::default());
    cx.simulate_mouse_down(p, gpui::MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    // The component throttles drag updates to 120 Hz.
    std::thread::sleep(std::time::Duration::from_millis(15));
    cx.simulate_mouse_move(
        point(x, end),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    cx.simulate_mouse_up(point(x, end), gpui::MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn merge_scrollbar_at_file_end(cx: &mut TestAppContext) {
    use super::super::merge::MergeAction;
    use super::compare::git;
    use gpui_component::input::RopeExt;
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let ours = format!("{}\n{}", "left ".repeat(60), "first side\n".repeat(69));
    let theirs = format!("{}\n{}", "right ".repeat(60), "second side\n".repeat(84));
    let content = format!("<<<<<<< HEAD\n{ours}=======\n{theirs}>>>>>>> other\n");
    std::fs::write(dir.path().join("a.go"), &content).unwrap();
    let status = git(dir.path(), &["status", "--porcelain"]);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == content);
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.start_merge(
                alula_core::ConflictVersions {
                    base: None,
                    ours: Some(ours.into_bytes()),
                    theirs: Some(theirs.into_bytes()),
                },
                w,
                cx,
            );
            s.merge_action(MergeAction::Accept(alula_code::ConflictChoice::Ours), w, cx);
        })
    });
    cx.run_until_parked();
    for (id, width) in [
        ("merge-left", 1200.),
        ("merge-result", 1500.),
        ("merge-right", 1280.),
    ] {
        resize_scroll_panes(cx, width);
        let pane = cx.debug_bounds(id).unwrap();
        let input = cx.update(|_, cx| {
            let s = view.read(cx);
            match id {
                "merge-left" => s.source_left.clone(),
                "merge-right" => s.source_right.clone(),
                _ => s.editor.clone(),
            }
        });
        let wheel = |cx: &mut gpui::VisualTestContext, dx, dy| {
            cx.simulate_event(ScrollWheelEvent {
                position: pane.center(),
                delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                touch_phase: TouchPhase::Started,
                ..Default::default()
            });
            cx.run_until_parked();
            cx.update(|_, cx| input.read(cx).code_scroll())
        };
        let right = wheel(cx, -9999., 0.).x;
        assert!(right > pane.size.width, "{id}");
        let bottom = wheel(cx, 0., -9999.);
        assert!(bottom.y > pane.size.height && bottom.x == right, "{id}");
        drag_scrollbar(cx, pane, true);
        cx.update(|_, cx| assert_eq!(input.read(cx).code_scroll(), point(right, px(0.)), "{id}"));
        cx.simulate_click(
            point(pane.center().x, pane.top() + px(15.)),
            Modifiers::default(),
        );
        cx.update(|_, cx| assert_eq!(input.read(cx).cursor_position().line, 0, "{id}"));
        drag_scrollbar(cx, pane, false);
        cx.update(|_, cx| assert_eq!(input.read(cx).code_scroll(), bottom, "{id}"));
        assert_eq!(wheel(cx, 9999., 0.), point(px(0.), bottom.y));
        // The horizontal scrollbar owns the bottom 16 px of a wide file.
        cx.simulate_click(
            point(pane.center().x, pane.bottom() - px(21.)),
            Modifiers::default(),
        );
        cx.update(|_, cx| {
            let r = input.read(cx);
            assert_eq!(
                r.cursor_position().line as usize + 1,
                r.text().lines_len(),
                "{id}"
            );
        });
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.go")).unwrap(),
        content
    );
    assert_eq!(git(dir.path(), &["status", "--porcelain"]), status);
}

#[gpui::test]
fn source_menu_clipboard(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _dir = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let p =
        cx.update(|_, cx| view.read(cx).reading.bounds[0].get().origin + point(px(12.), px(16.)));
    let menu = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    };
    cx.simulate_click(p, Modifiers::default());
    cx.simulate_keystrokes("cmd-a");
    menu(cx);
    click(cx, "menu-copy");
    let original = cx.update(|_, cx| view.read(cx).content.clone());
    cx.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), original));
    menu(cx);
    click(cx, "menu-unlock");
    cx.simulate_keystrokes("cmd-a");
    menu(cx);
    click(cx, "menu-cut");
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().is_empty()));
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), original));
    cx.simulate_keystrokes("shift-cmd-z");
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().is_empty()));
    menu(cx);
    click(cx, "menu-paste");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), original));
    use gpui::EntityInputHandler;
    let point = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let at = original.find("run").unwrap();
        let y = s.viewport.row_y(false, 1);
        let x = s
            .reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(at..at, rect, w, cx))
            .unwrap()
            .left();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("test_".into()));
        point(x, rect.top() + px(y + 6.))
    });
    cx.simulate_mouse_down(point, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(point, gpui::MouseButton::Right, Modifiers::default());
    click(cx, "menu-paste");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            original.replace("run", "test_run")
        )
    });
}

#[gpui::test]
fn source_menu_title_layout(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _dir = test_repo(&view, cx);
    for width in [1000., 1440.] {
        cx.simulate_resize(size(px(width), px(700.)));
        let bar = cx.debug_bounds("workspace-toolbar").unwrap();
        let sidebar = cx.debug_bounds("sidebar-toggle").unwrap();
        assert_eq!(bar.top(), px(0.));
        assert!(bar.size.height <= px(46.));
        if cfg!(target_os = "macos") {
            assert!(sidebar.left() >= px(78.));
        }
        assert!(sidebar.right() < cx.debug_bounds("project-label-0").unwrap().left());
        assert!(cx.debug_bounds("refresh").unwrap().right() < px(width));
        click(cx, "branch-picker");
        let card = cx.debug_bounds("branch-card").unwrap();
        assert!(card.top() >= bar.bottom() && card.right() <= px(width));
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn compact_menu_keeps_keyboard_and_wheel(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_resize(size(px(1000.), px(380.)));
    let p =
        cx.update(|_, cx| view.read(cx).reading.bounds[0].get().origin + point(px(12.), px(15.)));
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    let rect = cx.debug_bounds("line-menu").unwrap();
    assert!(rect.bottom() <= px(380.));
    let y = cx.debug_bounds("menu-location").unwrap().top();
    cx.simulate_event(ScrollWheelEvent {
        position: rect.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-180.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("menu-location").unwrap().top() < y);
    cx.simulate_keystrokes("up up enter");
    cx.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "a.go:1"));
}

#[gpui::test]
fn merge_whole_file_inline_choices(cx: &mut TestAppContext) {
    use alula_core::ConflictVersions;
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let first = "<<<<<<< HEAD\nA\n||||||| base\nX\n=======\nB\n>>>>>>> next\n";
    let second = "<<<<<<< HEAD\nC\n||||||| base\nY\n=======\nD\n>>>>>>> next\n";
    let content = format!("start\n{first}middle\n{second}end\n");
    std::fs::write(dir.path().join("a.go"), &content).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == content);
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.start_merge(
                ConflictVersions {
                    ours: Some(b"start\nA\nmiddle\nC\nend\n".to_vec()),
                    theirs: Some(b"start\nB\nmiddle\nD\nend\n".to_vec()),
                    base: Some(b"start\nX\nmiddle\nY\nend\n".to_vec()),
                },
                w,
                cx,
            )
        })
    });
    cx.run_until_parked();
    let result = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).editor.read(cx).value().to_string())
    };
    assert_eq!(result(cx), "start\nA\nmiddle\nC\nend\n");
    for width in [1400., 963., 1400.] {
        cx.simulate_resize(size(px(width), px(900.)));
        cx.run_until_parked();
        for (id, rail, pane) in [
            ("merge-file-ours", "merge-link-left", "merge-left"),
            ("merge-file-theirs", "merge-link-right", "merge-right"),
        ] {
            let button = cx.debug_bounds(id).unwrap();
            let lane = cx.debug_bounds(rail).unwrap();
            let code = cx.debug_bounds(pane).unwrap();
            assert!(
                (button.center().x - lane.center().x).abs() <= px(1.),
                "{id} {button:?} vs {lane:?}"
            );
            assert!(button.size.width >= px(24.) && button.size.height >= px(22.));
            assert!(button.left() >= lane.left() && button.right() <= lane.right());
            assert!(button.bottom() <= code.top());
            assert!((code.top() - button.center().y - px(13.)).abs() <= px(1.));
        }
    }
    for id in ["merge-left", "merge-result", "merge-right"] {
        assert!(cx.debug_bounds(id).unwrap().size.height > px(550.));
    }
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.source_left.read(cx).value().as_ref(),
            "start\nA\nmiddle\nC\nend\n"
        );
        assert_eq!(
            s.source_right.read(cx).value().as_ref(),
            "start\nB\nmiddle\nD\nend\n"
        );
    });
    assert!(
        cx.debug_bounds("merge-ours-0").unwrap().top()
            < cx.debug_bounds("merge-ours-1").unwrap().top()
    );
    let center = cx.debug_bounds("merge-result").unwrap().center();
    let row = cx.debug_bounds("merge-ours-1").unwrap().center().y;
    cx.simulate_click(point(center.x, row), Modifiers::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).merge.as_ref().unwrap().session.current(), 1));
    cx.simulate_input("手改");
    cx.run_until_parked();
    assert_eq!(result(cx), "start\nA\nmiddle\nC手改\nend\n");
    cx.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(result(cx), "start\nA\nmiddle\nC\nend\n");
    cx.simulate_click(center, Modifiers::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).merge.as_ref().unwrap().session.remaining(), 2));
    click(cx, "merge-ignore-ours-1");
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nend\n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(result(cx), "start\nA\nmiddle\nC\nend\n");
    click(cx, "merge-theirs-1");
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nend\n");
    let h = cx.update(|_, cx| view.read(cx).editor.read(cx).code_viewport().1);
    // The unused ribbon now ends at the boundary below D.
    let append = cx.debug_bounds("merge-ours-1").unwrap().center().y;
    assert!((append - row).abs() <= px(1.));
    click(cx, "merge-ours-1");
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nC\nend\n");
    for id in ["merge-ours-1", "merge-theirs-1"] {
        let actual = cx.debug_bounds(id).unwrap().center().y;
        assert!(
            (actual - row - h / 4.).abs() <= px(1.),
            "arrow {actual:?}, expected {:?}",
            row + h / 4.
        );
    }
    for (id, source) in [
        ("merge-link-left", "merge-left"),
        ("merge-link-right", "merge-right"),
    ] {
        let link = cx.debug_bounds(id).expect("connector gutter");
        let center = cx.debug_bounds("merge-result").unwrap();
        let side = cx.debug_bounds(source).unwrap();
        assert!(
            (px(32.)..=px(50.)).contains(&link.size.width)
                && link.size.height == center.size.height
        );
        assert_eq!(link.top(), side.top());
        if source == "merge-left" {
            assert_eq!((link.left(), link.right()), (side.right(), center.left()));
        } else {
            assert_eq!((link.left(), link.right()), (center.right(), side.left()));
        }
    }
    // Both sides are present. Drop just the left addition, then restore its arrow.
    click(cx, "merge-ignore-ours-1");
    cx.run_until_parked();
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nend\n");
    click(cx, "merge-restore-ours-1");
    click(cx, "merge-ours-1");
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nC\nend\n");
    click(cx, "undo-block");
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nend\n");
    click(cx, "redo-block");
    assert!(cx.debug_bounds("base-conflict").is_none());
    assert!(cx.debug_bounds("merge-progress").is_some());
    assert!(cx.debug_bounds("merge-complete").is_none());
    let before = cx.debug_bounds("merge-theirs-0").unwrap().center().y;
    click(cx, "merge-ours-0");
    cx.run_until_parked();
    let after = cx.debug_bounds("merge-theirs-0").unwrap().center().y;
    assert!((after - before).abs() <= px(1.));
    assert!(cx.debug_bounds("merge-complete").is_some());
    cx.update(|_, cx| assert_eq!(view.read(cx).merge.as_ref().unwrap().session.remaining(), 0));
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nC\nend\n");
    let notice = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).merge.as_ref().unwrap().complete_until)
    };
    assert!(notice(cx).is_some());
    click(cx, "undo-block");
    assert!(notice(cx).is_none());
    click(cx, "redo-block");
    let deadline = notice(cx).unwrap();
    cx.simulate_keystrokes("f7 shift-f7");
    assert_eq!(notice(cx), Some(deadline));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    cx.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
    assert!(notice(cx).is_none());
    let arrow = cx.debug_bounds("merge-theirs-0").unwrap();
    let ignore = cx.debug_bounds("merge-ignore-theirs-0").unwrap();
    let rail = cx.debug_bounds("merge-link-right").unwrap();
    assert!(rail.left() <= arrow.left() && arrow.right() <= ignore.left());
    assert!(ignore.right() <= rail.right());
    let from = cx.debug_bounds("merge-ours-0").unwrap();
    assert_eq!(ignore.center().y, arrow.center().y);
    assert!((from.center().y - arrow.center().y).abs() <= px(1.));
    assert!(arrow.size.height <= h && ignore.size.height <= h);
    click(cx, "merge-ignore-theirs-0");
    cx.run_until_parked();
    assert_eq!(result(cx), "start\nA\nmiddle\nD\nC\nend\n");
    let ignored = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            view.read(cx)
                .merge
                .as_ref()
                .unwrap()
                .session
                .decision(0)
                .ignored
        })
    };
    assert_eq!(ignored(cx), Some(alula_code::ConflictChoice::Theirs));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ignored(cx), None);
    cx.simulate_keystrokes("shift-cmd-z");
    assert!(ignored(cx).is_some());
    click(cx, "merge-restore-theirs-0");
    cx.run_until_parked();
    assert_eq!(ignored(cx), None);
    // Adding a line to the first conflict shifts the second result by one
    // line. Both second arrows should move by exactly half that distance.
    let old = cx.debug_bounds("merge-theirs-1").unwrap().center().y;
    click(cx, "merge-theirs-0");
    cx.run_until_parked();
    for id in ["merge-theirs-1", "merge-ours-1"] {
        let new = cx.debug_bounds(id).unwrap().center().y;
        assert!((new - old - h / 2.).abs() <= px(1.), "{old:?} -> {new:?}");
    }
    assert!(notice(cx).is_none());
    click(cx, "reset-one");
    assert!(notice(cx).is_none());
    let first = cx.debug_bounds("merge-ours-0").unwrap().center().y;
    cx.simulate_click(point(center.x, first), Modifiers::default());
    cx.simulate_input("改");
    cx.run_until_parked();
    assert!(notice(cx).is_some());
    let draft = result(cx);
    for key in ["escape", "enter", "tab shift-tab enter"] {
        click(cx, "cancel-conflict");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "unexpected platform alert");
        let card = cx.debug_bounds("prompt-card").unwrap();
        let keep = cx.debug_bounds("prompt-choice-0").unwrap();
        let discard = cx.debug_bounds("prompt-choice-1").unwrap();
        assert!(card.contains(&keep.center()) && card.contains(&discard.center()));
        assert!(keep.right() < discard.left() && keep.center().y == discard.center().y);
        assert!(!cx.simulate_close());
        click(cx, "sidebar-toggle");
        cx.simulate_keystrokes("cmd-1 cmd-z");
        cx.update(|_, cx| assert_eq!(view.read(cx).motion.fraction, 1.));
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).editing_conflict));
        assert_eq!(result(cx), draft);
    }
    click(cx, "cancel-conflict");
    click(cx, "prompt-choice-1");
    poll_until(&view, cx, |s| !s.editing_conflict && s.content_loaded);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.go")).unwrap(),
        content
    );
}

#[gpui::test]
fn reader_scroll_axis_stays_fixed_until_new_touch(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let code = format!("// {}\n", "column ".repeat(70)).repeat(190);
    std::fs::write(dir.path().join("a.go"), &code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == code);
    let position = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    let scroll = |cx: &mut gpui::VisualTestContext, dx, dy, phase| {
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            touch_phase: phase,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            (s.viewport.x[0].get(), s.reader.read(cx).scroll_top())
        })
    };
    use TouchPhase::{Ended, Moved, Started};
    let (x, y) = scroll(cx, -2., -111., Started);
    assert!(x == 0. && y > px(0.));
    assert_eq!(scroll(cx, -95., 0., Moved), (x, y));
    assert_eq!(scroll(cx, -75., 0., Ended), (x, y));
    assert_eq!(scroll(cx, -80., -10., Started), (80., y));
    assert_eq!(scroll(cx, 15., -125., Moved), (65., y));
    assert_eq!(scroll(cx, 0., 90., Ended), (65., y));
    let (x, up) = scroll(cx, 16., 50., Started);
    assert!(x == 65. && up < y);
}

#[cfg(unix)]
#[gpui::test]
fn source_blame_needs_only_one_git_read_and_wakes_the_window(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["commit", "-qam", "record local"]);
    let before = git(&root, &["status", "--porcelain"]);
    let trace = root.join(".git/author-read");
    fs::write(
        &trace,
        r#"#!/bin/sh
if test -f .git/count-reads; then
    for arg in "$@"; do
        case "$arg" in
            blame|var|symbolic-ref|for-each-ref|log|rev-parse) echo "$arg" >> .git/count-reads ;;
        esac
    done
fi
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&trace, fs::Permissions::from_mode(0o755)).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.git_executable = Some(trace);
            s.settings.hide_line_author = true;
            s.settings.refresh_seconds = 0;
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let reads = root.join(".git/count-reads");
    fs::write(&reads, "").unwrap();
    toggle_source_blame(win);
    // Keep the test clock frozen. The Git worker must wake the window itself.
    let start = Instant::now();
    while win.debug_bounds("blame-row-0").is_none() && start.elapsed() < Duration::from_secs(3) {
        win.run_until_parked();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(fs::read_to_string(&reads).unwrap(), "blame\n");
    assert!(win.debug_bounds("blame-row-0").is_some());
    win.update(|_, cx| {
        let rows = &view.read(cx).annotations.as_ref().unwrap().rows;
        assert_eq!(rows.line(0).unwrap().summary, "record local");
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
}

#[gpui::test]
fn source_blame_follows_new_commits_settings_and_the_keyboard(cx: &mut TestAppContext) {
    use super::compare::{git, repository};

    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["switch", "-qc", "feature"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.shortcuts.insert("blame".into(), "alt-9".into());
            s.save_settings();
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("alt-9");
    poll_until(&view, win, |s| s.annotations.is_some());
    let before = win.update(|_, cx| {
        let s = view.read(cx);
        let rows = s.annotations.clone().unwrap();
        assert!(rows.rows.line(0).unwrap().uncommitted);
        rows
    });
    git(&root, &["commit", "-qam", "new first line"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let head = std::str::from_utf8(&head).unwrap().trim();
    click(win, "refresh");
    poll_until(&view, win, |s| {
        !s.busy
            && s.annotations
                .as_ref()
                .is_some_and(|a| a.rows.line(0).unwrap().id == head)
    });
    let after = win.update(|_, cx| {
        let rows = view.read(cx).annotations.clone().unwrap();
        assert!(!Arc::ptr_eq(&before, &rows));
        assert!(!rows.is_personal(0));
        rows
    });
    click(win, "settings");
    click(win, "settings-git");
    super::config::reveal_tool(win, "branch-tint");
    click(win, "branch-tint");
    click(win, "settings");
    poll_until(&view, win, |s| {
        s.page == Page::Code && s.annotations.as_ref().is_some_and(|a| a.is_personal(0))
    });
    win.update(|_, cx| {
        let rows = view.read(cx).annotations.as_ref().unwrap();
        assert!(Arc::ptr_eq(&after, rows));
        assert!(!rows.is_personal(1));
    });
    toggle_source_blame(win);
    win.update(|_, cx| assert!(view.read(cx).annotations.is_none()));
    win.simulate_keystrokes("alt-9");
    poll_until(&view, win, |s| {
        s.annotations.as_ref().is_some_and(|a| a.is_personal(0))
    });
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
}
