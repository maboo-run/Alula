use super::*;
use std::{path::Path, time::Duration};

#[gpui::test]
fn explicit_path_recovers_from_error_and_opens_with_return(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let path = root.join("中文 sample.txt");
    std::fs::write(&path, "line\n").unwrap();
    click(win, "add-project");
    win.simulate_keystrokes("shift-cmd-g");
    assert!(win.debug_bounds("dialog-card").is_some());
    win.simulate_input("missing");
    win.simulate_keystrokes("enter");
    win.update(|_, cx| assert!(view.read(cx).tools.creation_error.is_some()));
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(path.to_str().unwrap());
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).tools.creation_error.is_none()));
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| s.content_loaded);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.root.as_ref(), Some(&root));
        assert_eq!(s.selected.as_deref(), Some(Path::new("中文 sample.txt")));
        assert_eq!(s.content, "line\n");
        assert!(s.dialog == Dialog::None);
    });
    win.simulate_keystrokes("shift-cmd-g escape");
    win.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None));
}

#[gpui::test]
fn diff_wrap_unified_and_restore(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.page = Page::Compare;
            s.selected = Some("example.rs".into());
            s.content_loaded = true;
            s.content = format!("{}end\ncontext\n", "新xyz".repeat(90));
            s.old_text = format!("{}before\ncontext\n", "旧xyz".repeat(65));
            s.set_rows(alula_code::diff(&s.old_text, &s.content));
            cx.notify();
        })
    });
    win.run_until_parked();
    let first = win.debug_bounds("cell-1-1").unwrap();
    let second = win.debug_bounds("cell-1-2").unwrap();
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("end");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).display.offset.get() > 0.));
    win.simulate_keystrokes("escape");
    click(win, "wrap-code");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.display.offset.get(), 0.);
        assert!(
            s.display
                .match_row(0, false, s.content.find("end").unwrap())
                > 1
        );
    });
    assert!(win.debug_bounds("cell-1-2").unwrap().top() > second.top() + first.size.height);
    click(win, "diff-layout");
    assert!(win.debug_bounds("unified-caption").is_some());
    assert!(win.debug_bounds("old-number-1").is_some());
    assert!(win.debug_bounds("new-number-1").is_some());
    win.simulate_keystrokes("alt-z");
    click(win, "diff-layout");
    assert_eq!(win.debug_bounds("cell-1-2").unwrap().top(), second.top());
    win.update(|_, cx| assert!(view.read(cx).content.ends_with("end\ncontext\n")));
}

#[gpui::test]
fn hovering_does_not_cover_open_popovers(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    for id in ["add-project", "branch-picker", "direct-compare"] {
        let p = win.debug_bounds(id).unwrap().center();
        let hover = |win: &mut gpui::VisualTestContext| {
            win.simulate_mouse_move(p, None, Modifiers::default());
            win.executor().advance_clock(Duration::from_millis(850));
            win.run_until_parked();
        };
        hover(win);
        win.update(|w, _| assert!(w.has_visible_tooltip(), "{id}"));
        win.simulate_click(p, Modifiers::default());
        hover(win);
        win.update(|w, _| assert!(!w.has_visible_tooltip(), "{id}"));
        win.simulate_keystrokes("escape");
        win.simulate_mouse_move(point(px(600.), px(550.)), None, Modifiers::default());
    }
}

#[gpui::test]
fn external_file_url_is_queued_during_dialog_and_reuses_open_paths(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("示例 #.txt");
    std::fs::write(&path, "example").unwrap();
    let (send, recv) = std::sync::mpsc::channel();
    win.simulate_keystrokes("shift-cmd-g");
    send.send(vec![reqwest::Url::from_file_path(&path).unwrap().into()])
        .unwrap();
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.external_opens = Some(recv);
            s.poll(w, cx);
            assert_eq!(s.root.as_ref(), Some(&repo.path().canonicalize().unwrap()));
        })
    });
    win.simulate_keystrokes("escape");
    poll_until(&view, win, |s| s.content_loaded && s.content == "example");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.projects.len(), 2);
        assert_eq!(s.selected.as_deref(), path.file_name().map(Path::new));
    });
}

#[gpui::test]
fn wrapping_keeps_source_bytes_caret_and_gutter_in_sync(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!(
        "// {} tail\npackage sample\nfunc target() {{}}\n",
        "开发abc ".repeat(72)
    );
    std::fs::write(repo.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let row = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).viewport.row_y(false, 1))
    };
    let before = row(win);
    click(win, "wrap-code");
    win.run_until_parked();
    assert!(row(win) > before + 40.);
    win.simulate_keystrokes("cmd-l 3 enter");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 2);
        assert_eq!(s.reader.read(cx).value().as_ref(), text);
        assert_eq!(s.viewport.x[0].get(), 0.);
    });
    win.simulate_keystrokes("alt-z");
    assert!((before - row(win)).abs() < 1.);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("a.go")).unwrap(),
        text
    );
}

#[gpui::test]
fn gutter_follows_head_and_never_shows_another_tabs_changes(cx: &mut TestAppContext) {
    use alula_code::DiffKind;
    let repo = compare::repository();
    let root = repo.path().canonicalize().unwrap();
    let status = compare::git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.source_changes.diff.markers.first() == Some(&DiffKind::Added)
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.source_changes.diff.markers[1], DiffKind::Equal);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
    });
    click(win, "source-lock");
    win.simulate_input("draft");
    win.update(|_, cx| assert!(view.read(cx).tools.modified));
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    win.update(|_, cx| assert!(!view.read(cx).tools.modified));
    win.simulate_keystrokes("cmd-w");
    win.update(|_, cx| assert!(view.read(cx).source_changes.diff.markers.is_empty()));
    assert_eq!(compare::git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn wrapped_source_jump_and_scrolled_toggle_retain_logical_position(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!(
        "package demo\nfunc run() {{ /* {} */ makeReport(42) }}\n{}",
        "中文 a ".repeat(80),
        "// following row\n".repeat(160)
    );
    std::fs::write(repo.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("alt-z");
    let origin = win.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let input = s.reader.clone();
        let pos = text[..text.find("makeReport").unwrap() + 3]
            .encode_utf16()
            .count();
        let hit = input.update(cx, |r, cx| {
            r.bounds_for_range(pos..pos, rect, w, cx).unwrap()
        });
        assert!(hit.top() > rect.top() + px(70.));
        hit.origin + point(px(0.), px(super::super::viewport::READER_INSET + 6.))
    });
    win.simulate_click(
        origin,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == text);
    let bounds = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    win.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-1120.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    let first = win.update(|_, cx| view.read(cx).viewport.first_visible());
    assert!(first > 20);
    for _ in 0..2 {
        win.simulate_keystrokes("alt-z");
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.viewport.first_visible().abs_diff(first) <= 1);
            assert_eq!(s.reader.read(cx).value().as_ref(), text);
        });
    }
}

#[gpui::test]
fn scrolled_diff_wrap_keeps_context_instead_of_jumping_to_the_active_hunk(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.page = Page::Compare;
            s.selected = Some("example.rs".into());
            s.content_loaded = true;
            let context = (1..180).map(|i| format!("line {i}\n")).collect::<String>();
            s.content = format!("{}end\n{context}", "新xyz".repeat(90));
            s.old_text = format!("{}before\n{context}", "旧xyz".repeat(65));
            s.set_rows(alula_code::diff(&s.old_text, &s.content));
            cx.notify();
        })
    });
    win.run_until_parked();
    let row = win.debug_bounds("diff-1").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: row.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -row.size.height * 52.)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let before = win.debug_bounds("cell-1-55").unwrap().top();
    for _ in 0..2 {
        click(win, "wrap-code");
        win.update(|_, cx| {
            let s = view.read(cx);
            let list = s.diff_scroll.0.borrow();
            let first = (-list.base_handle.offset().y / row.size.height).round() as usize;
            assert_eq!(s.display.unwrapped_row(first), 52);
        });
        let after = win
            .debug_bounds("cell-1-55")
            .expect("same line remains visible")
            .top();
        assert!((after - before).abs() < row.size.height);
    }
}

#[gpui::test]
fn search_step_change_and_minimap_keep_caret_history(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let status = || git(&root, &["status", "--porcelain"]);
    let before = status();
    let text = std::fs::read_to_string(root.join("b.txt")).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.hide_minimap = false;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| {
        !s.source_changes.diff.markers.is_empty() && s.reading.overview.is_some()
    });
    let cursor = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
            assert_eq!(s.content, text);
            s.reader.read(cx).cursor()
        })
    };
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("line 1");
    let first = text.find("line 1\n").unwrap();
    let second = text.find("line 10\n").unwrap();
    assert_eq!(cursor(win), first);
    win.simulate_keystrokes("enter escape");
    assert_eq!(cursor(win), second);
    win.simulate_keystrokes("f7 escape");
    assert_eq!(cursor(win), 0);
    click(win, "source-minimap");
    let map = cursor(win);
    assert!(map > second);
    for expected in [0, second, first] {
        click(win, "navigate-back");
        assert_eq!(cursor(win), expected);
    }
    for expected in [second, 0, map] {
        win.simulate_keystrokes("alt-cmd-right");
        assert_eq!(cursor(win), expected);
    }
    assert_eq!(status(), before);
}
