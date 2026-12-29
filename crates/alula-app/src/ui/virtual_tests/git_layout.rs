use super::compare::{git, repository};
use super::*;
use gpui::{MouseButton, VisualTestContext};
use std::{fs, path::Path};

fn resize_sidebar(cx: &mut VisualTestContext, width: f32) {
    let pane = cx.debug_bounds("sidebar-pane").unwrap();
    let start = point(pane.right() + px(3.), pane.center().y);
    let target = point(px(width), start.y);
    let left = MouseButton::Left;
    let mods = Modifiers::default();
    cx.simulate_mouse_move(start, None, mods);
    cx.simulate_mouse_down(start, left, mods);
    cx.simulate_mouse_move(start + point(px(8.), px(0.)), Some(left), mods);
    cx.run_until_parked();
    cx.simulate_mouse_move(target, Some(left), mods);
    cx.run_until_parked();
    cx.simulate_mouse_up(target, left, mods);
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("sidebar-pane").unwrap().size.width,
        px(width - 6.)
    );
}

fn check_merge_layout(view: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) {
    let pane = cx.debug_bounds("sidebar-pane").unwrap();
    let card = cx.debug_bounds("commit-details").unwrap();
    let subject = cx.debug_bounds("commit-subject").unwrap();
    let parents = cx.debug_bounds("commit-parents").unwrap();
    let filter = cx.debug_bounds("change-filter").unwrap();
    let row = cx.debug_bounds("history-1").unwrap();
    let title = cx.debug_bounds("history-title-1").unwrap();
    let date = cx.debug_bounds("history-date-1").unwrap();
    let drawer = cx.debug_bounds("drawer").unwrap();
    let first = cx.debug_bounds("file-0").unwrap();
    eprintln!(
        "sidebar {:?}, details {:?}, path search {:?}, history {:?}, title {:?}",
        pane.size.width, card.size.height, filter.size.width, row.size.width, title.size.width
    );
    assert!(subject.top() >= card.top() && subject.bottom() <= parents.top());
    assert!(parents.bottom() + px(7.) <= card.bottom());
    assert!(card.bottom() <= cx.debug_bounds("locate-active").unwrap().top());
    assert_eq!(filter.size.width, pane.size.width - px(24.));
    assert_eq!(first.top() - filter.bottom(), px(8.));
    assert!(first.bottom() <= drawer.top());
    assert_eq!(row.size.width, pane.size.width - px(8.));
    assert_eq!(row.size.width, drawer.size.width);
    assert_eq!(row.size.width, first.size.width);
    assert_eq!(title.right(), row.right() - px(8.));
    assert!(date.top() >= title.bottom() && date.bottom() <= row.bottom());
    assert!(cx.debug_bounds("log-query").unwrap().size.width > row.size.width - px(100.));

    // The old wrapper spanned the whole row even when the actual field
    // was only 18px. Hit the input's own clear button at the far right.
    cx.simulate_click(
        point(filter.right() - px(10.), filter.center().y),
        Modifiers::default(),
    );
    cx.simulate_input("item-021");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).comparison.tree[0].path,
            Path::new("item-021.txt")
        )
    });
    cx.simulate_click(
        point(filter.right() - px(18.), filter.center().y),
        Modifiers::default(),
    );
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).comparison.tree.len(), 116));
}

#[gpui::test]
fn history_scope_search_keeps_commit_filter_and_resolves_same_named_refs(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["update-ref", "refs/remotes/origin/base", "HEAD^"]);
    git(&root, &["tag", "base", "HEAD"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "drawer");
    poll_until(&view, win, |s| s.history.len() == 2);
    click(win, "log-query");
    win.simulate_input("Review");
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| {
        s.history.len() == 2 && s.timeline.query == "Review"
    });

    for (search, keys, expected, count) in [
        ("BaSe", "down enter", "refs/remotes/origin/base", 1),
        ("refs/tags/base", "enter", "refs/tags/base", 2),
        ("base", "down up enter", "refs/heads/base", 1),
        ("head", "enter", "HEAD", 2),
    ] {
        let generation = win.update(|_, cx| view.read(cx).history_generation);
        click(win, "log-scope");
        win.simulate_input(search);
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.history_generation, generation);
            assert_eq!(s.log_query.read(cx).value().as_ref(), "Review");
        });
        win.simulate_keystrokes(keys);
        win.update(|w, cx| {
            let s = view.read(cx);
            assert_eq!(s.timeline.branch.as_deref(), Some(expected));
            assert!(s.history_focus.is_focused(w));
            assert!(s.timeline.picker.is_none());
        });
        poll_until(&view, win, |s| {
            s.history.len() == count && !s.history_loading
        });
    }
    click(win, "log-scope");
    assert!(win.debug_bounds("log-scope-checked-1").is_some());
    click(win, "log-scope-row-0");
    poll_until(&view, win, |s| {
        s.timeline.branch.is_none() && s.history.len() == 2
    });
    assert_eq!(git(&root, &["branch", "--show-current"]), b"main\n");
}

#[gpui::test]
fn history_scope_empty_ime_scroll_and_dismissal_do_not_change_history(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    for n in 0..18 {
        git(&root, &["branch", &format!("feature/{n:02}"), "HEAD^"]);
    }
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "drawer");
    poll_until(&view, win, |s| s.history.len() == 2);
    click(win, "history-0");
    poll_until(&view, win, |s| s.page == Page::History && s.content_loaded);
    let generation = win.update(|_, cx| view.read(cx).history_generation);

    click(win, "log-scope");
    let field = win.update(|_, cx| {
        view.read(cx)
            .timeline
            .picker
            .as_ref()
            .unwrap()
            .query
            .clone()
    });
    win.update(|w, cx| {
        field.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "feature", None, w, cx)
        })
    });
    win.simulate_keystrokes("enter");
    win.update(|_, cx| assert!(field.read(cx).has_marked_text()));
    win.simulate_input("missing");
    win.simulate_keystrokes("down enter");
    assert!(win.debug_bounds("log-scope-empty").is_some());
    let search = win.debug_bounds("log-scope-search").unwrap();
    assert!(search.left() >= px(0.) && search.top() >= px(0.));
    win.simulate_click(
        point(search.right() - px(16.), search.center().y),
        Modifiers::default(),
    );
    win.update(|_, cx| assert!(field.read(cx).value().is_empty()));
    win.simulate_input("feature/");
    for _ in 0..15 {
        win.simulate_keystrokes("down");
    }
    let row = win.debug_bounds("log-scope-row-15").unwrap();
    assert!(row.bottom() <= px(640.));
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::History && s.timeline.picker.is_none());
        assert_eq!(s.history_generation, generation);
    });
    click(win, "log-scope");
    let field = win.update(|w, cx| {
        let s = view.read(cx);
        let input = &s.timeline.picker.as_ref().unwrap().query;
        assert!(input.read(cx).value().is_empty());
        assert!(input.read(cx).focus_handle(cx).is_focused(w));
        input.clone()
    });
    win.simulate_click(point(px(870.), px(450.)), Modifiers::default());
    // GPUI retains debug bounds for previously painted elements. Check the
    // state controlling the popover and the actual focus after dismissal.
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.timeline.picker.is_none());
        assert_eq!(s.history_generation, generation);
        assert!(!field.read(cx).focus_handle(cx).is_focused(w));
    });
}

#[gpui::test]
fn git_history_sidebar_fits_merge_details_search_and_rows(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    for i in 0..115 {
        fs::write(root.join(format!("item-{i:03}.txt")), "feature\n").unwrap();
    }
    git(&root, &["add", "*.txt"]);
    git(&root, &["commit", "-qm", "feature"]);
    let merge = git(
        &root,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD^",
            "-p",
            "HEAD",
            "-m",
            "Merge topic-202612222314159 into feature_test_sidebar_layout with the latest changes from development",
        ],
    );
    let merge = std::str::from_utf8(&merge).unwrap().trim();
    git(&root, &["update-ref", "HEAD", merge]);
    fs::write(root.join("b.txt"), "later\n").unwrap();
    git(
        &root,
        &[
            "commit",
            "-qam",
            "later",
            "-m",
            &"description line\n".repeat(60),
        ],
    );
    let head = git(&root, &["rev-parse", "HEAD"]);
    let status = git(&root, &["status", "--porcelain"]);

    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1400.), px(1060.)));
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.settings.history_height = 400.;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 5);
    click(cx, "log-query");
    cx.simulate_input("Review");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        !s.history_loading && !s.timeline.query.is_empty()
    });
    click(cx, "history-1");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected_commit.as_deref(), Some(merge));
        assert_eq!(s.history[1].parents.len(), 2);
        assert_eq!(s.compared_files.len(), 116);
    });
    for width in [355., 230., 480., 355.] {
        resize_sidebar(cx, width);
        check_merge_layout(&view, cx);
        if width == 230. {
            cx.simulate_resize(size(px(1400.), px(880.)));
            cx.run_until_parked();
            let card = cx.debug_bounds("commit-details").unwrap();
            let parents = cx.debug_bounds("commit-parents").unwrap();
            assert!(parents.bottom() + px(7.) <= card.bottom());
            assert!(
                cx.debug_bounds("file-0").unwrap().bottom()
                    < cx.debug_bounds("drawer").unwrap().top()
            );
            cx.simulate_resize(size(px(1400.), px(1060.)));
            cx.run_until_parked();
        }
    }

    let row = cx.debug_bounds("history-0").unwrap();
    cx.simulate_click(
        point(row.right() - px(3.), row.center().y),
        Modifiers::default(),
    );
    poll_until(&view, cx, |s| s.content_loaded && s.content == "later\n");
    let card = cx.debug_bounds("commit-details").unwrap();
    let subject = cx.debug_bounds("commit-subject").unwrap();
    let parents = cx.debug_bounds("commit-parents").unwrap();
    assert!(parents.bottom() < card.bottom());
    assert!(cx.debug_bounds("file-0").unwrap().bottom() < cx.debug_bounds("drawer").unwrap().top());
    for dy in [-2000., 2000.] {
        cx.simulate_event(ScrollWheelEvent {
            position: card.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("commit-parents").unwrap(), parents);
        assert_eq!(
            cx.debug_bounds("commit-subject").unwrap().top() < subject.top(),
            dy < 0.
        );
    }
    cx.simulate_keystrokes("down");
    poll_until(&view, cx, |s| {
        s.selected_commit.as_deref() == Some(merge) && s.content_loaded
    });
    cx.simulate_keystrokes("down");
    poll_until(&view, cx, |s| {
        s.selected_commit.as_ref() == Some(&s.history[2].id) && s.content_loaded
    });
    assert!(cx.debug_bounds("commit-details").unwrap().size.height < px(100.));
    cx.simulate_keystrokes("up");
    poll_until(&view, cx, |s| {
        s.selected_commit.as_deref() == Some(merge) && s.content_loaded
    });

    click(cx, "change-filter");
    cx.simulate_input("item-021");
    cx.run_until_parked();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "feature\n");
    let diff_width = cx.debug_bounds("diff-scrollbars").unwrap().size.width;
    for hidden in [true, false, true, false] {
        click(cx, "sidebar-toggle");
        cx.run_until_parked();
        let extra = cx.debug_bounds("diff-scrollbars").unwrap().size.width - diff_width;
        assert_eq!(extra, if hidden { px(355.) } else { px(0.) });
    }
    click(cx, "code");
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected_commit.as_deref(), Some(merge));
        assert_eq!(s.selected.as_deref(), Some(Path::new("item-021.txt")));
        assert_eq!(s.review_filter.read(cx).value().as_str(), "item-021");
        assert_eq!(s.log_query.read(cx).value().as_str(), "Review");
        assert_eq!(s.content, "feature\n");
    });
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

fn hover_stash(win: &mut VisualTestContext, row: &'static str) {
    let pos = win.debug_bounds(row).unwrap().center();
    win.simulate_mouse_move(pos, None, Modifiers::default());
    win.run_until_parked();
}

#[gpui::test]
fn stash_hover_actions_and_time_follow_resized_sidebar(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(
        &root,
        &["checkout", "-qb", &"feature_long_branch_".repeat(7)],
    );
    for n in 0..2 {
        fs::write(root.join("b.txt"), n.to_string()).unwrap();
        git(
            &root,
            &["stash", "push", "-m", &"very long title ".repeat(20)],
        );
    }
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root, cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "stash-drawer");
    assert!(win.debug_bounds("stash-delete-0").is_none());
    assert!(win.debug_bounds("stash-restore-0").is_none());
    for width in [230., 480., 284.] {
        resize_sidebar(win, width);
        let date = win.debug_bounds("stash-date-0").unwrap();
        hover_stash(win, "stash-preview-0");
        let row = win.debug_bounds("stash-preview-0").unwrap();
        let title = win.debug_bounds("stash-title-0").unwrap();
        let branch = win.debug_bounds("stash-branch-0").unwrap();
        let restore = win.debug_bounds("stash-restore-0").unwrap();
        let delete = win.debug_bounds("stash-delete-0").unwrap();
        assert!(win.debug_bounds("stash-delete-1").is_none());
        assert_eq!(date, win.debug_bounds("stash-date-0").unwrap());
        assert_eq!(
            row.size.width,
            win.debug_bounds("stash-drawer").unwrap().size.width
        );
        assert!(title.right() <= restore.left() && restore.right() <= delete.left());
        assert!(branch.right() <= date.left() && date.size.width > px(75.));
        assert!(delete.bottom() <= date.top());
        assert_eq!(delete.right(), row.right() - px(8.));
        assert_eq!(delete.right(), date.right());
        win.simulate_mouse_move(delete.center(), None, Modifiers::default());
        win.run_until_parked();
        click(win, "stash-delete-0");
        assert!(win.debug_bounds("stash-delete-title").is_some());
        win.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
        click(win, "cancel-stash");
    }
}

#[gpui::test]
fn stash_sidebar_preview_and_actions_follow_distinct_ids(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    fs::write(root.join("c.txt"), "untracked\n").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "preview"]);
    fs::write(root.join("other"), "restore me").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "action"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "drawer");
    poll_until(&view, win, |s| !s.history.is_empty());
    click(win, "stash-drawer");
    assert!(
        win.debug_bounds("drawer").unwrap().bottom()
            < win.debug_bounds("stash-drawer").unwrap().top()
    );
    click(win, "stash-preview-1");
    poll_until(&view, win, |s| {
        s.page == Page::Stashes && s.compared_files.len() == 2 && s.content_loaded
    });
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.selected.as_deref() == Some(Path::new("c.txt")) && s.content_loaded
    });
    let preview = win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.history_visible() && s.review_readonly());
        s.selected_stash.clone()
    });
    hover_stash(win, "stash-preview-0");
    click(win, "stash-restore-0");
    assert!(win.debug_bounds("stash-pop").is_some());
    fs::write(root.join("new"), "new").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "insert"]);
    click(win, "confirm-stash");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().unwrap().stashes.len() == 3
    });
    assert_eq!(fs::read(root.join("other")).unwrap(), b"restore me");
    assert!(!root.join("new").exists());
    hover_stash(win, "stash-preview-1");
    click(win, "stash-delete-1");
    assert!(win.debug_bounds("stash-delete-title").is_some());
    click(win, "cancel-stash");
    hover_stash(win, "stash-preview-1");
    click(win, "stash-delete-1");
    click(win, "confirm-stash");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().unwrap().stashes.len() == 2
    });
    assert!(root.join("other").exists());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected_stash, preview);
        assert_eq!(s.selected.as_deref(), Some(Path::new("c.txt")));
    });
    hover_stash(win, "stash-preview-0");
    click(win, "stash-restore-0");
    click(win, "stash-pop");
    click(win, "confirm-stash");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().unwrap().stashes.len() == 1
    });
    assert!(root.join("new").exists());
    hover_stash(win, "stash-preview-0");
    click(win, "stash-delete-0");
    click(win, "confirm-stash");
    poll_until(&view, win, |s| {
        !s.busy && s.selected_stash.is_none() && s.selected.is_none()
    });
    assert!(win.debug_bounds("stash-empty").is_some());
    click(win, "new-stash");
    win.simulate_input("fresh");
    click(win, "submit-dialog");
    poll_until(&view, win, |s| {
        !s.busy && s.page == Page::Stashes && s.compared_files.len() == 2 && s.content_loaded
    });
    click(win, "history-0");
    poll_until(&view, win, |s| s.page == Page::History && s.content_loaded);
    click(win, "stash-drawer");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.settings.stash_open && s.page == Page::History && s.content_loaded);
    });
    assert!(win.debug_bounds("history-0").is_some());
}

#[gpui::test]
fn stash_drawer_animates_reverses_and_shares_space_with_history(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    fs::write(root.join("draft.txt"), "draft").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "drawer"]);
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.settings.history_height = 3000.;
            s.settings.stash_height = 150.;
            s.open(root, cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "drawer");
    poll_until(&view, win, |s| !s.history.is_empty());
    let positions = |win: &mut VisualTestContext| {
        let history = win.debug_bounds("drawer").unwrap();
        let stash = win.debug_bounds("stash-drawer").unwrap();
        assert!(history.bottom() < stash.top());
        (history.top(), stash.top())
    };
    let step = |win: &mut VisualTestContext| {
        win.executor()
            .advance_clock(std::time::Duration::from_millis(30));
        win.update(|w, _| w.refresh());
        win.run_until_parked();
        positions(win)
    };
    let closed = positions(win);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = false));
    click(win, "stash-drawer");
    assert_eq!(positions(win), closed);
    step(win);
    step(win);
    let opening = step(win);
    assert!(opening.0 > closed.0 && opening.1 < closed.1);
    click(win, "stash-drawer");
    assert_eq!(positions(win), opening);
    // Closing rows are clipped and still drawn, but no longer actionable.
    let actions = win.debug_bounds("stash-actions-0").unwrap();
    let delete = point(
        actions.right() - actions.size.width / 4.,
        actions.center().y,
    );
    win.simulate_click(delete, Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None));
    let reversing = step(win);
    assert!(opening.1 < reversing.1 && reversing.1 < closed.1);
    step(win);
    assert_eq!(step(win), closed);
    click(win, "stash-drawer");
    for _ in 0..7 {
        step(win);
    }
    let opened = positions(win);
    assert!(opened.0 > opening.0 && opened.1 < opening.1);
    assert!((closed.1 - opened.1 - px(150.)).abs() < px(1.));
    click(win, "stash-drawer");
    let closing = step(win);
    assert!(opened.1 < closing.1 && closing.1 < closed.1);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    assert_eq!(step(win), closed);
    click(win, "stash-drawer");
    assert_eq!(positions(win), opened);
}

#[gpui::test]
fn stash_height_navigation_and_project_isolation(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let other = repository();
    let other_root = other.path().canonicalize().unwrap();
    fs::write(root.join("z.txt"), "only here").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "first"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "stash-drawer");
    let initial = win.debug_bounds("stash-drawer").unwrap().center();
    let moved = initial - point(px(0.), px(80.));
    let m = Modifiers::default();
    win.simulate_mouse_down(initial, MouseButton::Left, m);
    win.simulate_mouse_move(moved, Some(MouseButton::Left), m);
    win.simulate_mouse_up(moved, MouseButton::Left, m);
    win.run_until_parked();
    click(win, "stash-drawer");
    click(win, "stash-drawer");
    assert!((win.debug_bounds("stash-drawer").unwrap().center().y - moved.y).abs() < px(2.));
    click(win, "drawer");
    win.simulate_resize(size(px(1000.), px(640.)));
    win.run_until_parked();
    click(win, "stash-preview-0");
    poll_until(&view, win, |s| s.page == Page::Stashes && s.content_loaded);
    assert!(
        win.debug_bounds("file-1").unwrap().bottom() <= win.debug_bounds("drawer").unwrap().top()
    );
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.selected.as_deref() == Some(Path::new("z.txt"))
    });
    click(win, "code");
    click(win, "git");
    poll_until(&view, win, |s| {
        s.page == Page::Stashes
            && s.content_loaded
            && s.selected.as_deref() == Some(Path::new("z.txt"))
    });
    click(win, "refresh-stash");
    poll_until(&view, win, |s| !s.busy);
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.load_project(other_root.clone(), true, Some(w), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.selected_stash.is_none() && s.compared_files.is_empty() && s.settings.stash_open);
        assert!(s.snapshot.as_ref().unwrap().stashes.is_empty());
    });
    win.update(|w, cx| view.update(cx, |s, cx| s.load_project(root.clone(), true, Some(w), cx)));
    poll_until(&view, win, |s| {
        s.page == Page::Stashes
            && s.content_loaded
            && s.selected.as_deref() == Some(Path::new("z.txt"))
    });

    // Closing the drawer elsewhere must not restore a hidden stash preview.
    win.update(|w, cx| view.update(cx, |s, cx| s.load_project(other_root, true, Some(w), cx)));
    poll_until(&view, win, |s| s.page == Page::Changes && !s.busy);
    click(win, "stash-drawer");
    win.update(|w, cx| view.update(cx, |s, cx| s.load_project(root, true, Some(w), cx)));
    poll_until(&view, win, |s| s.page == Page::Changes && !s.busy);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.settings.stash_open && !s.content_loaded && s.selected.is_none());
    });
}

#[gpui::test]
fn stash_index_preview_noop_and_settings_refresh(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["add", "b.txt"]);
    git(
        &root,
        &["restore", "--worktree", "--source=HEAD", "--", "b.txt"],
    );
    git(&root, &["stash", "push", "-u", "-m", "index only"]);
    fs::write(root.join("other"), "next preview").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "other"]);
    fs::write(root.join("draft"), "withdraw").unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "stash-drawer");
    click(win, "stash-preview-1");
    poll_until(&view, win, |s| s.page == Page::Stashes && s.content_loaded);
    let original = win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.compared_files, [Path::new("b.txt")]);
        assert!(s.content.starts_with("local\n") && !s.old_text.starts_with("local\n"));
        assert!(s.review_readonly());
        s.selected_stash.clone()
    });
    click(win, "new-stash");
    fs::remove_file(root.join("draft")).unwrap();
    click(win, "submit-dialog");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().unwrap().changes.is_empty()
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected_stash, original);
        assert_eq!(s.snapshot.as_ref().unwrap().stashes.len(), 2);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert!(s.log.last().unwrap().contains("未创建新贮藏"));
    });
    for remaining in [1, 0] {
        click(win, "settings");
        git(
            &root,
            &[
                "stash",
                "drop",
                if remaining == 1 {
                    "stash@{1}"
                } else {
                    "stash@{0}"
                },
            ],
        );
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                assert!(s.page == Page::Settings);
                s.read_snapshot(true, cx);
            })
        });
        poll_until(&view, win, |s| {
            s.snapshot.as_ref().unwrap().stashes.len() == remaining
        });
        win.simulate_keystrokes("escape");
        poll_until(&view, win, |s| {
            s.page == Page::Stashes && !s.comparison.loading && (remaining == 0 || s.content_loaded)
        });
        win.update(|_, cx| {
            let s = view.read(cx);
            if remaining == 1 {
                assert_eq!(
                    s.selected_stash.as_ref(),
                    Some(&s.snapshot.as_ref().unwrap().stashes[0].id)
                );
                assert_eq!(s.compared_files, [Path::new("other")]);
                assert_eq!(s.selected.as_deref(), Some(Path::new("other")));
                assert_eq!(s.content, "next preview");
            } else {
                assert!(s.selected_stash.is_none() && s.selected.is_none());
                assert!(
                    s.compared_files.is_empty()
                        && s.comparison.tree.is_empty()
                        && !s.content_loaded
                        && s.content.is_empty()
                );
            }
        });
    }
}

#[gpui::test]
fn stash_collapse_restores_staged_review_and_keeps_history_open(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    fs::write(root.join("z.txt"), "stashed").unwrap();
    git(&root, &["stash", "push", "-u", "-m", "preview"]);
    let path = root.join("b.txt");
    let staged = fs::read_to_string(&path)
        .unwrap()
        .replace("line 20\n", "first change\n")
        .replace("line 150\n", "second change\n");
    fs::write(&path, &staged).unwrap();
    git(&root, &["add", "b.txt"]);
    fs::write(&path, "working copy").unwrap();
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1400.), px(1100.)));
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.settings.git_staged_first = true;
            s.open(root, cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "git");
    click(win, "drawer");
    poll_until(&view, win, |s| !s.history.is_empty());
    click(win, "stash-drawer");
    click(win, "change-filter");
    win.simulate_input("b.txt");
    win.run_until_parked();
    click(win, "check-file-0");
    click(win, "read-change-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.staged && s.content == staged
    });
    win.update(|_, cx| view.update(cx, |s, cx| s.jump_change(true, cx)));
    win.run_until_parked();
    let scroll = win.update(|_, cx| view.read(cx).diff_scroll.0.borrow().base_handle.offset().y);
    assert!(scroll < px(0.));
    click(win, "stash-preview-0");
    poll_until(&view, win, |s| s.page == Page::Stashes && s.content_loaded);
    click(win, "file-1");
    poll_until(&view, win, |s| s.content == "stashed");
    click(win, "stash-drawer");
    poll_until(&view, win, |s| s.page == Page::Changes && s.content_loaded);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.history_visible() && !s.settings.stash_open && !s.review_readonly());
        assert!(s.compared_files.is_empty() && s.comparison.tree.is_empty());
        assert_eq!(s.changes_filter.read(cx).value().as_str(), "b.txt");
        assert!(s.sidebar_review.checked.contains(Path::new("b.txt")));
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert_eq!(s.display.target, Some(alula_core::DiffTarget::Staged));
        assert_eq!(s.content, staged);
        assert_eq!(s.change_index, 1);
        assert_eq!(s.diff_scroll.0.borrow().base_handle.offset().y, scroll);
    });
    click(win, "stash-drawer");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    click(win, "stash-preview-0");
    poll_until(&view, win, |s| {
        s.page == Page::Stashes && s.content == "stashed"
    });
}

#[gpui::test]
fn stash_collapse_by_drag_rejects_late_previews_in_a_clean_worktree(cx: &mut TestAppContext) {
    use super::super::Response;
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["stash", "push", "-m", "preview"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root, cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    // Start from Files. The stash drawer belongs to Git even in this case.
    win.update(|_, cx| view.update(cx, |s, cx| s.show_stashes(cx)));
    poll_until(&view, win, |s| s.page == Page::Stashes && s.content_loaded);
    let (key, late_list) = win.update(|_, cx| {
        let s = view.read(cx);
        (
            s.session.key(),
            Response::StashFiles(
                s.repo_generation,
                s.listing_generation,
                s.selected_stash.clone().unwrap(),
                Ok(vec!["late.txt".into()]),
            ),
        )
    });
    let start = win.debug_bounds("stash-drawer").unwrap().center();
    let end = point(
        start.x,
        win.debug_bounds("sidebar-pane").unwrap().bottom() - px(20.),
    );
    let m = Modifiers::default();
    win.simulate_mouse_down(start, MouseButton::Left, m);
    win.simulate_mouse_move(end, Some(MouseButton::Left), m);
    win.simulate_mouse_up(end, MouseButton::Left, m);
    win.run_until_parked();
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.sender.send(late_list).unwrap();
            s.sender
                .send(Response::File(key, Err(anyhow::anyhow!("late file"))))
                .unwrap();
            s.poll(w, cx);
            assert!(s.page == Page::Changes && !s.settings.stash_open);
            assert!(!s.comparison.loading && s.comparison.error.is_none());
            assert!(s.compared_files.is_empty() && s.comparison.tree.is_empty());
            assert!(s.load_error.is_none() && s.selected.is_none() && !s.content_loaded);
            assert!(s.rows.is_empty() && s.content.is_empty() && s.old_text.is_empty());
        })
    });
    click(win, "code");
    click(win, "git");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
}
