use super::compare::{git, repository};
use super::*;
use std::{fs, path::Path};

pub(super) fn click_twice(cx: &mut gpui::VisualTestContext, id: &'static str) {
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
    cx.run_until_parked();
}

fn wheel(cx: &mut gpui::VisualTestContext, id: &'static str, dx: f32, dy: f32) {
    let position = cx.debug_bounds(id).unwrap().center();
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn git_tab_restores_the_selected_commit_file_and_exact_scroll(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["commit", "-qam", "later revision"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let old = String::from_utf8(git(&root, &["rev-parse", "HEAD^"])).unwrap();
    let (view, cx) = workspace(cx);
    // Leave room for the history drawer and the change path filter.
    cx.simulate_resize(size(px(1400.), px(1100.)));
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 3);
    click(cx, "history-1");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    click(cx, "change-filter");
    cx.run_until_parked();
    cx.update(|w, cx| {
        assert!(
            view.read(cx)
                .review_filter
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        )
    });
    cx.simulate_input("b.txt");
    cx.run_until_parked();
    click(cx, "file-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    click(cx, "cell-1-3");
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    let cell = "cell-1-91";
    wheel(cx, cell, 0., -84.5);
    wheel(cx, cell, -62., 0.);
    let position = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.page == Page::History && s.return_page == Page::Changes);
            assert_eq!(s.selected_commit.as_deref(), Some(old.trim()));
            assert_eq!(s.review_filter.read(cx).value().as_str(), "b.txt");
            assert_eq!(s.comparison.tree.len(), 1);
            assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
            assert_eq!(s.change_index, 1);
            assert!(!s.content.starts_with("local"));
            assert_eq!(
                s.display.target,
                Some(alula_core::DiffTarget::Commit(old.trim().into()))
            );
            let dy = s.diff_scroll.0.borrow().base_handle.offset().y;
            assert!(dy < px(-200.) && s.display.offset.get() > 0.);
            (dy, s.display.offset.get())
        })
    };
    let at = position(cx);
    let top = cx.debug_bounds(cell).unwrap().top();
    click_twice(cx, cell);
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    click(cx, "navigate-back");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::History));
    poll_until(&view, cx, |s| s.content_loaded);
    assert_eq!(position(cx), at);
    assert_eq!(cx.debug_bounds(cell).unwrap().top(), top);
    click_twice(cx, cell);
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.content.starts_with("local"));
        assert_eq!(s.reader.read(cx).cursor_position().line, 91);
    });
    click(cx, "source-lock");
    cx.simulate_input("draft ");
    cx.run_until_parked();
    click(cx, "git");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::History, "Git lost the commit comparison");
        assert!(
            s.content_loaded && !s.comparison.loading && !s.compared_files.is_empty(),
            "the first frame must show the comparison, not a loading placeholder"
        );
    });
    poll_until(&view, cx, |s| s.content_loaded);
    assert_eq!(position(cx), at);
    assert_eq!(cx.debug_bounds(cell).unwrap().top(), top);
    click(cx, "bookmarks");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified && s.reader.read(cx).value().contains("draft "));
    });
    click(cx, "code");
    click(cx, "git");
    // Leave while the commit listing is in flight. A late response cannot
    // reset the source or replace our pending return with an empty view.
    click(cx, "code");
    poll_until(&view, cx, |s| s.content_loaded && s.page == Page::Code);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && s.page == Page::History);
    assert_eq!(position(cx), at);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    click(cx, "code");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "git");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    assert!(
        !fs::read_to_string(root.join("b.txt"))
            .unwrap()
            .contains("draft ")
    );
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
}

#[gpui::test]
fn worktree_review_resumes_only_for_an_unchanged_diff(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("line 150\n", "local change\n");
    // Larger than the snapshot cache. Returning must only retain the location.
    let text = format!("{text}{}", "padding\n".repeat(20_010));
    fs::write(&path, &text).unwrap();
    let index = git(&root, &["ls-files", "-s"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 2);
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    let offset = cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_index, 1);
        s.diff_scroll.0.borrow().base_handle.offset().y
    });
    assert!(offset < px(-500.));
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.simulate_keystrokes("alt-cmd-left");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.drawers.browsing);
        assert_eq!(s.change_index, 1);
        assert_eq!(s.diff_scroll.0.borrow().base_handle.offset().y, offset);
    });
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    fs::write(&path, "replacement\n").unwrap();
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_index, 0);
        assert_eq!(s.content, "replacement\n");
        assert!(s.selected_hunks.is_empty());
    });
    assert_eq!(git(&root, &["ls-files", "-s"]), index);
}

#[gpui::test]
fn staged_jump_navigates_back_through_code_to_the_original_diff(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    fs::write(root.join("a.txt"), "other file\n").unwrap();
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-qm", "second file"]);
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("line 151\n", "staged edit\n");
    fs::write(&path, &text).unwrap();
    git(&root, &["add", "b.txt"]);
    fs::write(&path, format!("working edit\n{text}")).unwrap();
    let index = git(&root, &["ls-files", "-s"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("other file")
    });
    click(win, "keep-tab-0");
    click(win, "git");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "scope-staged");
    poll_until(&view, win, |s| {
        s.content_loaded && s.staged && s.content.contains("staged edit")
    });
    win.simulate_keystrokes("f7");
    win.run_until_parked();
    let position = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.page == Page::Changes && s.staged);
            assert_eq!(s.display.target, Some(alula_core::DiffTarget::Staged));
            assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
            assert_eq!(s.change_index, 1);
            assert_eq!(s.content, text);
            s.diff_scroll.0.borrow().base_handle.offset().y
        })
    };
    let y = position(win);
    assert!(y < px(-500.));
    click(win, "compare-worktree");
    poll_until(&view, win, |s| s.page == Page::Code && s.content_loaded);
    let line = win.update(|_, cx| view.read(cx).reader.read(cx).cursor_position().line);
    assert!(line >= 150);
    click(win, "tab-title-0-a.txt");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("other file")
    });
    click(win, "navigate-back");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.starts_with("working edit")
    });
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, line));
    click(win, "navigate-back");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    poll_until(&view, win, |s| s.content_loaded);
    assert_eq!(position(win), y);
    win.simulate_keystrokes("alt-cmd-right");
    poll_until(&view, win, |s| s.page == Page::Code && s.content_loaded);
    win.update(|_, cx| assert!(view.read(cx).can_travel(false)));
    click(win, "navigate-forward");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("other file")
    });
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.starts_with("working edit")
    });
    win.simulate_keystrokes("alt-cmd-left");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    poll_until(&view, win, |s| s.content_loaded);
    assert_eq!(position(win), y);
    assert_eq!(git(&root, &["ls-files", "-s"]), index);
}

#[gpui::test]
fn source_blame_survives_git_round_trip_until_disabled(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    toggle_source_blame(win);
    poll_until(&view, win, |s| s.annotations.is_some());
    click(win, "git");
    poll_until(&view, win, |s| s.page == Page::Changes && s.content_loaded);
    win.update(|_, cx| assert!(!view.read(cx).tools.blame_enabled));
    git(&root, &["commit", "-qam", "while away"]);
    click(win, "code");
    poll_until(&view, win, |s| s.page == Page::Code && s.content_loaded);
    win.update(|_, cx| assert!(view.read(cx).tools.blame_enabled));
    poll_until(&view, win, |s| s.annotations.is_some());
    win.update(|_, cx| {
        let rows = &view.read(cx).annotations.as_ref().unwrap().rows;
        assert_eq!(rows.line(0).unwrap().summary, "while away");
    });
    toggle_source_blame(win);
    click(win, "git");
    click(win, "code");
    poll_until(&view, win, |s| s.page == Page::Code && s.content_loaded);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.blame_enabled && s.annotations.is_none());
    });
}
