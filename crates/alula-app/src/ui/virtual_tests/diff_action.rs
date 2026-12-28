use super::compare::{git, repository};
use super::*;
use std::path::Path;

fn check_button(cx: &mut gpui::VisualTestContext) {
    let expand = cx.debug_bounds("expand-reader").unwrap();
    let open = cx
        .debug_bounds("compare-worktree")
        .expect("open workspace file");
    let layout = cx.debug_bounds("diff-layout").unwrap();
    assert!(expand.right() <= open.left() && open.right() <= layout.left());
    assert!((open.center().y - layout.center().y).abs() < px(1.));
    assert!(cx.debug_bounds("blame").is_none());
}

#[gpui::test]
fn commit_toolbar_opens_only_an_existing_worktree_file_at_the_preview_line(
    cx: &mut TestAppContext,
) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 2);
    click(cx, "history-0");
    poll_until(&view, cx, |s| {
        s.page == Page::History && s.content_loaded && s.display.deleted
    });
    check_button(cx);
    select_code(cx, "cell-0-1", "cell-0-1", false, "gone");
    let blank = cx.debug_bounds("diff-scrollbars").unwrap().center();
    cx.simulate_click(blank, Modifiers::default());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.display.selected_text(&s.rows).is_none());
    });
    let session = cx.update(|_, cx| view.read(cx).session.key());
    click(cx, "compare-worktree");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.page == Page::History
                && s.session.accepts(&session)
                && s.reading.tabs.paths().is_empty()
        );
        assert_eq!(s.selected.as_deref(), Some(Path::new("a.txt")));
    });
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    cx.simulate_keystrokes("f7");
    click(cx, "snapshot-new");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.preview_left, Some(false));
        assert_eq!(s.reader.read(cx).cursor_position().line, 90);
    });
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert!(s.content.starts_with("local\n"));
        assert_eq!(s.reader.read(cx).cursor_position().line, 91);
    });
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert_eq!(s.change_index, 1);
        assert!(!s.content.starts_with("local\n"));
    });
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn staged_rename_opens_the_current_path_without_changing_the_index(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["mv", "b.txt", "新 文件.txt"]);
    let status = git(&root, &["status", "--porcelain"]);
    let index = git(&root, &["ls-files", "-s"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && s.page == Page::Changes);
    click(cx, "scope-staged");
    poll_until(&view, cx, |s| s.content_loaded && s.staged);
    check_button(cx);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("新 文件.txt")));
        assert!(!s.content.starts_with("local\n"));
    });
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("新 文件.txt")));
        assert!(s.content.starts_with("local\n"));
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(git(&root, &["ls-files", "-s"]), index);
}

fn three_changes(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<Workspace>,
    &mut gpui::VisualTestContext,
) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("line 100\n", "第二处 修改\n")
        .replace("line 199\n", "last\n");
    std::fs::write(path, text).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    poll_until(&view, win, |s| {
        s.content_loaded && s.review.starts.len() == 3
    });
    (repo, view, win)
}

#[gpui::test]
fn diff_counter_tracks_visible_changes_and_keeps_keyboard_navigation(cx: &mut TestAppContext) {
    let (repo, view, win) = three_changes(cx);
    let status = git(repo.path(), &["status", "--porcelain"]);
    let row = win.debug_bounds("diff-0").unwrap().size.height;
    let position = win.debug_bounds("diff-scrollbars").unwrap().center();
    let scroll = |win: &mut gpui::VisualTestContext, lines: f32, expected| {
        win.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), row * lines)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.change_index, expected);
            assert!(s.selected_hunks.is_empty());
        });
        assert!(
            win.debug_bounds(
                ["diff-counter-1-3", "diff-counter-2-3", "diff-counter-3-3"][expected]
            )
            .is_some()
        );
    };
    scroll(win, -90., 1);
    assert!(win.debug_bounds("cell-1-102").is_some());
    win.simulate_keystrokes("f7");
    assert!(win.debug_bounds("cell-1-201").is_some());
    scroll(win, 75., 1);
    scroll(win, 250., 0);
    click(win, "diff-layout");
    win.simulate_keystrokes("alt-z");
    scroll(win, -250., 2);
    scroll(win, 250., 0);
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), status);
}

fn select_code(
    win: &mut gpui::VisualTestContext,
    start: &'static str,
    end: &'static str,
    reverse: bool,
    expected: &str,
) {
    let x = win
        .debug_bounds(if start.starts_with("cell-0") {
            "text-0"
        } else {
            "text-1"
        })
        .unwrap()
        .left();
    let a = win.debug_bounds(start).unwrap();
    let b = win.debug_bounds(end).unwrap();
    let from = point(x + px(1.), a.center().y);
    let to = point(b.right() - px(36.), b.center().y);
    let (from, to) = if reverse { (to, from) } else { (from, to) };
    drag_and_copy(win, from, to, expected);
}

fn drag_and_copy(
    win: &mut gpui::VisualTestContext,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    expected: &str,
) {
    let left = gpui::MouseButton::Left;
    win.simulate_mouse_down(from, left, Modifiers::default());
    win.simulate_mouse_move(to, Some(left), Modifiers::default());
    win.simulate_mouse_up(to, left, Modifiers::default());
    win.simulate_keystrokes("cmd-c");
    win.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected));
}

#[gpui::test]
fn diff_drag_copies_only_the_selected_version_and_resets_on_click(cx: &mut TestAppContext) {
    let (repo, view, win) = three_changes(cx);
    let index = git(repo.path(), &["ls-files", "-s"]);
    let unit = win.update(|w, cx| {
        let ts = w.text_system();
        let font = ts.resolve_font(&gpui::font(cx.theme().mono_font_family.clone()));
        ts.ch_advance(font, px(view.read(cx).settings.font_size))
            .unwrap()
    });
    let x = win.debug_bounds("text-1").unwrap().left();
    let y = win.debug_bounds("cell-1-1").unwrap().center().y;
    drag_and_copy(win, point(x + unit, y), point(x + unit * 4., y), "oca");
    assert!(win.debug_bounds("diff-selection-1-1").is_some());
    assert!(win.debug_bounds("diff-selection-0-1").is_none());
    let check_cleared = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.is_diff_view() && s.preview_left.is_none());
            assert!(s.display.selected_text(&s.rows).is_none());
        })
    };
    win.simulate_keystrokes("escape");
    check_cleared(win);
    select_code(win, "cell-1-1", "cell-1-3", false, "local\nline 1\nadded");
    select_code(win, "cell-0-1", "cell-0-3", true, "line 1\nadded\nfirst");
    let at = win.debug_bounds("cell-0-2").unwrap().center();
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("".into())));
    win.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    click(win, "menu-copy");
    win.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "line 1\nadded\nfirst"
        )
    });
    click(win, "cell-0-2");
    check_cleared(win);
    win.simulate_keystrokes("cmd-c");
    win.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "added"));
    win.simulate_keystrokes("f7");
    select_code(
        win,
        "cell-1-102",
        "cell-1-103",
        true,
        "第二处 修改\nline 101",
    );
    click(win, "diff-layout");
    check_cleared(win);
    select_code(
        win,
        "cell-0-101",
        "cell-1-102",
        true,
        "line 100\n第二处 修改",
    );
    select_code(win, "cell-0-101", "cell-0-101", false, "line 100");
    select_code(
        win,
        "cell-1-102",
        "cell-1-103",
        false,
        "第二处 修改\nline 101",
    );
    click(win, "wrap-code");
    select_code(
        win,
        "cell-1-92",
        "cell-1-93",
        false,
        &format!("second {}\nline 91", "x".repeat(220)),
    );
    click(win, "snapshot-new");
    win.simulate_keystrokes("escape");
    check_cleared(win);
    assert_eq!(git(repo.path(), &["ls-files", "-s"]), index);
}

#[gpui::test]
fn diff_file_click_wakes_the_view_without_waiting_for_maintenance(cx: &mut TestAppContext) {
    use std::{
        fs,
        time::{Duration, Instant},
    };
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let source = (0..1000).fold(String::from("package example\n"), |mut text, i| {
        use std::fmt::Write;
        writeln!(text, "var item{i} = {i}").unwrap();
        text
    });
    fs::write(root.join("c.go"), &source).unwrap();
    git(&root, &["add", "c.go"]);
    let edited = source.replace("item500 = 500", "item500 = 900");
    fs::write(root.join("c.go"), &edited).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    poll_until(&view, win, |s| s.content_loaded);
    let bench = std::env::var_os("ALULA_BENCH_DIFF").is_some();
    for turn in 0..if bench { 16 } else { 2 } {
        let (button, file) = if turn % 2 == 0 {
            ("read-change-1", "c.go")
        } else {
            ("read-change-0", "b.txt")
        };
        let start = Instant::now();
        let mut now = start;
        click(win, button);
        loop {
            if bench {
                let next = Instant::now();
                win.executor().advance_clock(next - now);
                now = next;
            }
            // Leave the maintenance timer frozen in normal regression tests.
            win.run_until_parked();
            if win.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(s.selected.as_deref(), Some(Path::new(file)));
                if !s.content_loaded {
                    return false;
                }
                if file == "c.go" {
                    assert_eq!(s.old_text, source);
                    assert_eq!(s.content, edited);
                    assert_eq!(s.review.starts, vec![501]);
                    assert!(!s.rows[501].new.as_ref().unwrap().changed.is_empty());
                }
                true
            }) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "diff response did not wake the window for {file}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(win.debug_bounds("diff-scrollbars").is_some());
        if bench {
            eprintln!("file click {file} {}ms", start.elapsed().as_millis());
        }
        if file == "c.go" {
            while win.update(|_, cx| view.read(cx).display.coloring) {
                win.run_until_parked();
                assert!(start.elapsed() < Duration::from_secs(4));
                std::thread::sleep(Duration::from_millis(1));
            }
            win.update(|_, cx| {
                let s = view.read(cx);
                assert!(!s.rows[501].new.as_ref().unwrap().highlights.is_empty());
                assert_eq!(s.review.starts, vec![501]);
            });
            if bench {
                eprintln!("file colored {file} {}ms", start.elapsed().as_millis());
            }
        }
    }
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn late_diff_colors_preserve_scroll_and_drag_and_ignore_old_requests(cx: &mut TestAppContext) {
    use super::super::Response;
    let (_repo, view, win) = three_changes(cx);
    // Split the two worker messages deterministically, even on fast machines.
    let (tx, wake, old, key, rows) = win.update(|_, cx| {
        view.update(cx, |s, _| {
            let old = s.session.key();
            let key = s.session.request(s.selected.clone().unwrap());
            let file = s.take_diff_file();
            let mut colored = (*file.rows).clone();
            colored[101]
                .new
                .as_mut()
                .unwrap()
                .highlights
                .push(alula_code::Highlight {
                    range: 0.."第二处".len(),
                    kind: "string",
                });
            s.sender
                .send(Response::DiffPreview(key.clone(), file))
                .unwrap();
            (
                s.sender.clone(),
                s.diff_ready.clone(),
                old,
                key,
                Arc::new(colored),
            )
        })
    });
    wake.try_send(()).unwrap();
    win.run_until_parked();
    win.simulate_keystrokes("f7");
    select_code(
        win,
        "cell-1-102",
        "cell-1-103",
        true,
        "第二处 修改\nline 101",
    );
    let bounds = win.debug_bounds("cell-1-102").unwrap();
    tx.send(Response::DiffColors(old, Arc::default())).unwrap();
    wake.try_send(()).unwrap();
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).display.coloring));
    tx.send(Response::DiffColors(key, rows.clone())).unwrap();
    wake.try_send(()).unwrap();
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(Arc::ptr_eq(&s.rows, &rows));
        assert!(!s.display.coloring);
        assert_eq!(s.change_index, 1);
        assert_eq!(
            s.display.selected_text(&s.rows).as_deref(),
            Some("第二处 修改\nline 101")
        );
    });
    assert_eq!(win.debug_bounds("cell-1-102").unwrap(), bounds);
    assert!(win.debug_bounds("diff-selection-1-102").is_some());
}
