use super::compare::{git, repository};
use super::*;
use gpui::{MouseButton, VisualTestContext};
use std::{fs, path::Path, time::Duration};

fn right_click(cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

fn reselect(view: &gpui::Entity<Workspace>, win: &mut VisualTestContext, id: &'static str) {
    let state = |win: &mut VisualTestContext| {
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(
                s.content_loaded,
                "reselecting {id} replaced the diff with a loading page"
            );
            (
                s.session.key(),
                s.display.target.clone(),
                s.change_index,
                s.display.selected_line.get(),
                s.selected_hunks.clone(),
                s.preview_left,
                s.diff_scroll.0.borrow().base_handle.offset(),
                s.display.offset.get(),
            )
        })
    };
    let before = state(win);
    for _ in 0..2 {
        click(win, id);
        win.run_until_parked();
        assert_eq!(state(win), before);
    }
}

#[gpui::test]
fn repeated_diff_clicks_preserve_scope_viewport_and_pending_load(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["add", "b.txt"]);
    let path = root.join("b.txt");
    let working = fs::read_to_string(&path)
        .unwrap()
        .replace("line 140\n", "worktree edit\n");
    fs::write(&path, &working).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    poll_until(&view, win, |s| s.content_loaded && !s.staged);
    click(win, "cell-1-142");
    reselect(&view, win, "read-change-0");
    click(win, "read-change-1");
    let pending = win.update(|_, cx| view.read(cx).session.key());
    click(win, "read-change-1");
    win.update(|_, cx| assert!(view.read(cx).session.accepts(&pending)));
    poll_until(&view, win, |s| s.content_loaded && s.staged);
    win.update(|_, cx| assert!(!view.read(cx).content.contains("worktree edit")));
    reselect(&view, win, "read-change-1");
    fs::write(&path, [0xff, 0xfe]).unwrap();
    click(win, "read-change-0");
    poll_until(&view, win, |s| s.load_error.is_some());
    fs::write(&path, &working).unwrap();
    click(win, "read-change-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == working && !s.staged
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn blame_hover_and_menu_follow_original_file_and_line(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let original = "before.go";
    git(&root, &["config", "user.name", "林晓明 LongAuthorName"]);
    fs::write(root.join(original), "package demo\nfunc Original() {}\n").unwrap();
    git(&root, &["add", original]);
    git(&root, &["commit", "-qm", "original method"]);
    let hash = git(&root, &["rev-parse", "HEAD"]);
    let hash = std::str::from_utf8(&hash).unwrap().trim();
    git(&root, &["mv", original, "after.go"]);
    git(&root, &["commit", "-qm", "rename"]);
    fs::write(
        root.join("after.go"),
        "// local\npackage demo\nfunc Original() {}\n",
    )
    .unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("Original")
    });
    toggle_source_blame(cx);
    poll_until(&view, cx, |s| s.annotations.is_some());
    let author = cx
        .debug_bounds("blame-row-2")
        .expect("author and date hit area");
    let gutter = cx.debug_bounds("source-gutter").unwrap();
    assert!(author.left() > gutter.left() && author.right() < gutter.right());
    cx.simulate_mouse_move(author.center(), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(850));
    cx.run_until_parked();
    assert!(cx.debug_bounds("blame-tip-2").unwrap().size.height > px(32.));
    let local = cx.debug_bounds("blame-row-0").unwrap().center();
    right_click(cx, local);
    assert!(cx.debug_bounds("menu-uncommitted").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    right_click(cx, point(author.right() - px(8.), author.center().y));
    click(cx, "menu-blame-commit");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected_commit.as_deref(), Some(hash));
        assert_eq!(s.selected.as_deref(), Some(Path::new(original)));
        let line = s.history_anchor.as_ref().unwrap();
        assert_eq!((line.line, line.original_line), (3, 2));
        assert_eq!(line.summary, "original method");
        assert_eq!(s.motion.diff_row, Some(1));
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn consistent_tree_names_and_roles_in_source_changes_and_comparison(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let files = [
        "a.go",
        "a_generated_feature_with_long_name_test.go",
        "api_mock.go",
    ];
    for name in files {
        fs::write(root.join(name), "package demo\n").unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "add tests"]);
    for name in files {
        fs::write(root.join(name), "package demo\n// edited\n").unwrap();
    }
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    let check = |cx: &mut VisualTestContext, roles: [&'static str; 2]| {
        let labels = ["file-name-0", "file-name-1", "file-name-2"];
        let height = cx.debug_bounds(labels[0]).unwrap().size.height;
        for id in labels {
            assert_eq!(cx.debug_bounds(id).unwrap().size.height, height);
        }
        for id in roles {
            let marker = cx.debug_bounds(id).unwrap();
            assert!(marker.size.width > px(100.) && marker.size.height > px(20.));
        }
    };
    check(cx, ["project-test-1", "project-mock-2"]);
    let mut natural_width = None;
    for width in [230., 480., 230.] {
        click(cx, "sidebar-toggle");
        cx.update(|_, cx| view.update(cx, |s, _| s.settings.sidebar_width = width));
        click(cx, "sidebar-toggle");
        cx.run_until_parked();
        let label = cx.debug_bounds("file-name-1").unwrap();
        let text = cx
            .debug_bounds("tree-text-a_generated_feature_with_long_name_test.go")
            .unwrap();
        assert_eq!(text.left(), label.left());
        assert_eq!(
            text.size.width,
            *natural_width.get_or_insert(text.size.width)
        );
        assert_eq!(text.right() > label.right(), width == 230.);
        assert!(label.right() <= cx.debug_bounds("git-file-mark-1").unwrap().left());
    }
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    for id in ["changes-test-1", "changes-mock-2"] {
        assert!(cx.debug_bounds(id).is_some());
    }
    click(cx, "direct-compare");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    check(cx, ["review-test-2", "review-mock-3"]);
    assert!(
        cx.debug_bounds("tree-text-a_generated_feature_with_long_name_test.go")
            .is_some()
    );
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn review_scrollbars_drag_both_axes_without_selecting_a_hunk(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("line 59\n", "middle\n");
    fs::write(path, text).unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    let body = cx.debug_bounds("diff-scrollbars").expect("diff track area");
    let drag = |cx: &mut VisualTestContext, x: f32, y: f32, dx: f32, dy: f32| {
        let from = body.origin + point(px(x), px(y));
        let to = from + point(px(dx), px(dy));
        cx.simulate_mouse_move(from, None, Modifiers::default());
        cx.run_until_parked();
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        // GPUI throttles thumb movement to 120 Hz.
        std::thread::sleep(Duration::from_millis(15));
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    };
    drag(cx, f32::from(body.size.width) - 6., 16., 0., 160.);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.diff_scroll.0.borrow().base_handle.offset().y < px(-100.));
        assert_eq!(s.change_index, 1);
    });
    drag(cx, 20., f32::from(body.size.height) - 6., 180., 0.);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.display.offset.get() > 60.);
        assert_eq!(s.change_index, 1);
        assert!(s.selected_hunks.is_empty() && s.display.selected_line.get().is_none());
    });
    cx.simulate_keystrokes("alt-z");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).display.offset.get(), 0.));
}

#[gpui::test]
fn review_vertical_scrollbar_stays_at_edge_after_pan_and_resize(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "direct-compare");
    win.simulate_input("base");
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| s.page == Page::Compare && s.content_loaded);
    for (unified, width) in [(false, 1200.), (true, 1460.)] {
        if unified {
            click(win, "diff-layout");
        }
        win.run_until_parked();
        let offset = |win: &mut VisualTestContext| {
            let track = win.debug_bounds("diff-scrollbars").unwrap();
            win.update(|_, cx| {
                let s = view.read(cx);
                let list = s.diff_scroll.0.borrow();
                assert_eq!(s.comparison.base, "refs/heads/base");
                assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
                assert_eq!(s.unified, unified);
                assert_eq!(track.right(), list.base_handle.bounds().right());
                assert!(s.selected_hunks.is_empty() && s.display.selected_line.get().is_none());
                (s.display.offset.get(), -list.base_handle.offset().y)
            })
        };
        let pan = |win: &mut VisualTestContext, dx| {
            let position = win.debug_bounds("diff-scrollbars").unwrap().center();
            win.simulate_event(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
                touch_phase: TouchPhase::Started,
                ..Default::default()
            });
            win.run_until_parked();
            offset(win)
        };
        let (end, top) = pan(win, -9999.);
        assert!(end > 100. && top == px(0.), "{end} {top:?}");
        let pane = win.debug_bounds("diff-scrollbars").unwrap();
        super::reader::drag_scrollbar(win, pane, false);
        let (x, bottom) = offset(win);
        assert!(x == end && bottom > pane.size.height, "{x} {bottom:?}");
        super::reader::resize_scroll_panes(win, width);
        let resized = win.debug_bounds("diff-scrollbars").unwrap();
        assert_ne!(resized.right(), pane.right());
        let (clamped, _) = offset(win);
        assert!(clamped > 0. && clamped <= end);
        super::reader::drag_scrollbar(win, resized, true);
        assert_eq!(offset(win), (clamped, top));
        assert_eq!(pan(win, 9999.), (0., top));
    }
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn branch_and_history_hover_use_each_snapshot_and_clear_on_exit(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("methods.go");
    let source = |name: &str| {
        format!(
            "package demo\nfunc {name}() int {{ return 1 }}\nfunc Main() int {{ return {name}() }}\n{}",
            "// padding\n".repeat(90)
        )
    };
    fs::write(&path, source("BeforeCalc")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "before"]);
    git(&root, &["branch", "-f", "base"]);
    fs::write(&path, source("AfterCalc")).unwrap();
    git(&root, &["commit", "-qam", "after"]);
    fs::write(&path, source("LocalCalc")).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("LocalCalc")
    });
    click(cx, "direct-compare");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    let verify = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, name: &str| {
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.simulate_modifiers_change(cmd);
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(
                view.read(cx)
                    .reading
                    .hover
                    .as_ref()
                    .unwrap()
                    .preview
                    .is_none()
            )
        });
        let immediate = cx
            .debug_bounds("symbol-underline")
            .expect("underline before lookup");
        assert!(immediate.left() < at.x && immediate.right() > at.x && immediate.top() > at.y);
        assert!(cx.debug_bounds("symbol-pointer").unwrap().contains(&at));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            let h = s.reading.hover.as_ref().expect("hover on identifier");
            let p = h.preview.as_ref().expect("resolved review snapshot");
            assert!(p.signature.contains(name), "{} missing {name}", p.signature);
            assert_eq!(p.location, "methods.go:2");
            assert!(s.selected_hunks.is_empty());
        });
        let underline = cx.debug_bounds("symbol-underline").unwrap();
        assert_eq!(underline, immediate);
        assert!(underline.left() < at.x && underline.right() > at.x && underline.top() > at.y);
        cx.simulate_modifiers_change(Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).reading.hover.is_none()));
    };
    let word = |cx: &mut VisualTestContext, side: usize| {
        let x = cx.debug_bounds(["text-0", "text-1"][side]).unwrap().left();
        let row = cx.debug_bounds(["cell-0-3", "cell-1-3"][side]).unwrap();
        point(x + px(202.), row.center().y)
    };
    for (side, name) in ["BeforeCalc", "AfterCalc"].into_iter().enumerate() {
        let at = word(cx, side);
        verify(cx, at, name);
    }
    reselect(&view, cx, "file-0");
    click(cx, "swap-compare");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("BeforeCalc")
    });
    click(cx, "diff-layout");
    cx.run_until_parked();
    let at = word(cx, 1);
    verify(cx, at, "BeforeCalc");
    cx.simulate_mouse_move(at, None, cmd);
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).reading.hover.is_none()));
    click(cx, "diff-layout");
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 4);
    click(cx, "history-0");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    let at = word(cx, 1);
    verify(cx, at, "AfterCalc");
    reselect(&view, cx, "file-0");
    let row = cx.debug_bounds("cell-1-3").unwrap();
    cx.simulate_mouse_move(point(row.right() - px(28.), row.center().y), None, cmd);
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).reading.hover.is_none()));
    click(cx, "snapshot-old");
    cx.run_until_parked();
    let at = cx.update(|_, cx| {
        let s = view.read(cx);
        let start = s
            .old_text
            .lines()
            .nth(2)
            .unwrap()
            .find("BeforeCalc")
            .unwrap();
        let glyph = s.reader.read(cx).code_match_bounds(2, start..start + 10)[0];
        s.reading.bounds[0].get().origin
            + point(px(0.), px(s.viewport.row_y(false, 2)))
            + glyph.center()
    });
    verify(cx, at, "BeforeCalc");
    reselect(&view, cx, "file-0");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).preview_left.is_none()));
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
}
