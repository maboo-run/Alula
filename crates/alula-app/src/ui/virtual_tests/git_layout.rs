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
    click(win, "stash-delete-1");
    assert!(win.debug_bounds("stash-delete-title").is_some());
    click(win, "cancel-stash");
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
    click(win, "stash-restore-0");
    click(win, "stash-pop");
    click(win, "confirm-stash");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().unwrap().stashes.len() == 1
    });
    assert!(root.join("new").exists());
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
    win.update(|_, cx| assert!(!view.read(cx).settings.stash_open));
    assert!(win.debug_bounds("history-0").is_some());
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
