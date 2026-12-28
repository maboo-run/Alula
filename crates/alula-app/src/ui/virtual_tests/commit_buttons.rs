use super::compare::{git, repository};
use super::*;
use std::{
    fs,
    time::{Duration, Instant},
};

#[cfg(unix)]
#[gpui::test]
fn push_waits_for_git_and_keeps_failed_review_for_retry(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let bare = tempfile::tempdir().unwrap();
    let local = bare.path().to_str().unwrap();
    git(&root, &["clone", "--local", "--bare", "-q", ".", local]);
    git(&root, &["remote", "add", "origin", local]);
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&root, &["branch", "--set-upstream-to=origin/main", "main"]);
    let before = git(&root, &["rev-parse", "HEAD"]);
    git(&root, &["commit", "-qam", "ready to send"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let hook = root.join(".git/hooks/pre-push");
    fs::write(
        &hook,
        r#"#!/bin/sh
echo attempt >> .git/attempts
for i in 1 2 3 4 5 6 7 8 9 10; do
    test -f .git/finish && break
    sleep 0.2
done
test -f .git/allow
"#,
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    win.simulate_keystrokes("shift-cmd-k");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::Transfer && s.remote.ready()
    });
    click(win, "transfer-cancel");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    assert!(!root.join(".git/attempts").exists());
    win.simulate_keystrokes("shift-cmd-k");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::Transfer && s.remote.ready()
    });
    let cancel = win.debug_bounds("transfer-cancel").unwrap().center();
    let serial = win.update(|_, cx| view.read(cx).remote.serial);
    click(win, "transfer-apply");
    win.run_until_parked();
    let pending = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(
                s.busy && s.overlay == Overlay::Transfer,
                "push dismissed before Git replied"
            );
            assert_eq!(s.remote.serial, serial);
            assert!(!s.remote.ready());
            assert!(!s.operation_cancel.is_cancelled());
        });
        assert!(toolbar_gap(win) < px(20.));
    };
    pending(win);
    for id in ["transfer-apply", "transfer-check", "remote-close"] {
        click(win, id);
    }
    win.simulate_click(point(px(8.), px(80.)), Modifiers::default());
    win.simulate_keystrokes("cmd-enter escape");
    pending(win);
    assert_eq!(git(bare.path(), &["rev-parse", "HEAD"]), before);
    poll_until(&view, win, |_| root.join(".git/attempts").exists());
    win.simulate_click(cancel, Modifiers::default());
    pending(win);
    fs::write(root.join(".git/finish"), "").unwrap();
    poll_until(&view, win, |s| !s.busy);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Transfer && s.remote.ready());
        assert!(s.feedback.is_some());
    });
    assert!(win.debug_bounds("transfer-error").is_some());
    assert_eq!(git(bare.path(), &["rev-parse", "HEAD"]), before);
    fs::write(root.join(".git/allow"), "").unwrap();
    win.simulate_keystrokes("cmd-enter");
    pending(win);
    poll_until(&view, win, |s| !s.busy && s.overlay == Overlay::None);
    assert_eq!(git(bare.path(), &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
    assert_eq!(
        fs::read_to_string(root.join(".git/attempts"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    win.update(|_, cx| assert!(view.read(cx).feedback.is_none()));
    win.simulate_keystrokes("shift-cmd-k escape");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
}

#[cfg(unix)]
#[gpui::test]
fn rejected_commit_retains_the_dialog_and_message_until_retry(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let before = git(&root, &["rev-parse", "HEAD"]);
    git(&root, &["add", "b.txt"]);
    let hook = root.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\necho 'please retry' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    win.simulate_keystrokes("cmd-k");
    win.simulate_input("keep my message");
    click(win, "submit-dialog");
    win.simulate_keystrokes("cmd-enter escape");
    win.update(|_, cx| assert!(view.read(cx).dialog == Dialog::Commit));
    poll_until(&view, win, |s| !s.busy);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.dialog == Dialog::Commit);
        assert_eq!(s.form.read(cx).value().as_str(), "keep my message");
    });
    assert!(win.debug_bounds("commit-dialog-error").is_some());
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), before);
    fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    win.simulate_keystrokes("cmd-enter");
    poll_until(&view, win, |s| !s.busy && s.dialog == Dialog::None);
    assert_eq!(
        git(&root, &["log", "-1", "--format=%s"]),
        b"keep my message\n"
    );
    assert_eq!(git(&root, &["rev-parse", "HEAD^"]), before);
    fs::write(root.join("b.txt"), "only this file\n").unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.change_counts() == (1, 0));
    click(win, "file-0");
    poll_until(&view, win, |s| s.can_commit_file());
    click(win, "branch-picker");
    click(win, "branch-action-1");
    win.simulate_input("single file");
    win.simulate_keystrokes("cmd-enter");
    win.update(|_, cx| assert!(view.read(cx).dialog == Dialog::CommitFile));
    poll_until(&view, win, |s| {
        !s.busy && s.dialog == Dialog::None && s.overlay == Overlay::None
    });
    assert_eq!(git(&root, &["show", "HEAD:b.txt"]), b"only this file\n");
}

#[gpui::test]
fn commit_and_push_review_share_scope_and_fit_narrow_sidebars(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    fs::write(root.join("other.txt"), "keep local").unwrap();
    let before = git(&root, &["rev-parse", "HEAD"]);
    // Seed a local tracking branch without pushing anything.
    let bare = tempfile::tempdir().unwrap();
    let local = bare.path().to_str().unwrap();
    git(&root, &["clone", "--local", "--bare", "-q", ".", local]);
    git(&root, &["remote", "add", "origin", local]);
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&root, &["branch", "--set-upstream-to=origin/main", "main"]);

    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "check-file-0");
    for width in [230., 284., 420.] {
        // Resizable panels use the configured width only on first layout.
        click(cx, "sidebar-toggle");
        cx.update(|_, cx| view.update(cx, |s, _| s.settings.sidebar_width = width));
        click(cx, "sidebar-toggle");
        cx.run_until_parked();
        let pane = cx.debug_bounds("sidebar-pane").unwrap();
        assert_eq!(pane.size.width, px(width - 6.));
        let field = cx.debug_bounds("commit-message").unwrap();
        let commit = cx.debug_bounds("sidebar-commit").expect("提交");
        let push = cx.debug_bounds("commit-review-push").expect("提交并推送");
        assert!(commit.left() >= pane.left() && push.right() <= pane.right());
        assert!(field.bottom() <= commit.top() && commit.right() < push.left());
        assert_eq!(commit.top(), push.top());
        assert_eq!(commit.bottom(), push.bottom());
        assert!(
            commit.size.width >= px(48.) && push.size.width >= px(86.),
            "{commit:?} {push:?}"
        );
    }
    let blocked = |cx: &mut gpui::VisualTestContext| {
        for id in ["sidebar-commit", "commit-review-push"] {
            click(cx, id);
            cx.run_until_parked();
            cx.update(|_, cx| {
                let s = view.read(cx);
                assert!(
                    !s.busy && s.overlay == Overlay::None && s.sidebar_review.committing.is_none()
                );
            });
            assert_eq!(git(&root, &["rev-parse", "HEAD"]), before);
        }
    };
    blocked(cx); // a checked file with no message
    click(cx, "commit-message");
    cx.simulate_input("review one");
    cx.run_until_parked();
    click(cx, "check-file-0");
    blocked(cx); // a message with neither a checked file nor staged changes
    click(cx, "check-file-0");
    click(cx, "commit-review-push");
    poll_until(&view, cx, |s| !s.busy && s.overlay == Overlay::Transfer);
    // A non-empty review accepts Down to select the first outgoing commit.
    let serial = cx.update(|_, cx| view.read(cx).remote.serial);
    let deadline = Instant::now() + Duration::from_secs(8);
    while cx.update(|_, cx| view.read(cx).remote.serial == serial) {
        cx.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        assert!(
            Instant::now() < deadline,
            "no outgoing commit in push preview"
        );
        std::thread::sleep(Duration::from_millis(6));
    }
    assert_eq!(git(&root, &["log", "-1", "--format=%s"]), b"review one\n");
    assert_eq!(
        git(&root, &["show", "--pretty=", "--name-only", "HEAD"]),
        b"b.txt\n"
    );
    assert_eq!(git(&root, &["status", "--porcelain"]), b"?? other.txt\n");
    assert_eq!(git(bare.path(), &["rev-parse", "HEAD"]), before);

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Changes && s.overlay == Overlay::None);
        assert!(s.composer.read(cx).value().is_empty() && s.sidebar_review.checked.is_empty());
    });
    click(cx, "check-file-0");
    click(cx, "commit-message");
    cx.simulate_input("commit remaining");
    cx.run_until_parked();
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (0, 0));
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    assert_eq!(
        git(&root, &["log", "-1", "--format=%s"]),
        b"commit remaining\n"
    );
    assert_eq!(
        git(&root, &["show", "--pretty=", "--name-only", "HEAD"]),
        b"other.txt\n"
    );
    assert_eq!(git(&root, &["rev-parse", "HEAD~2"]), before);
    assert_eq!(git(bare.path(), &["rev-parse", "HEAD"]), before);
}

#[gpui::test]
fn history_path_filter_does_not_change_the_checked_commit_scope(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    fs::write(root.join("a.txt"), "new content\n").unwrap();
    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1400.), px(1100.)));
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "check-all-files");
    click(cx, "change-filter");
    cx.simulate_input("a.txt");
    cx.run_until_parked();
    let scope = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.sidebar_review.checked.len(), 2);
            let visible = s.visible_changes(cx);
            assert_eq!(visible.len(), 1);
            assert_eq!(visible[0].path, std::path::Path::new("a.txt"));
        });
    };
    scope(cx);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 2);
    click(cx, "history-0");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    click(cx, "change-filter");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("b.txt");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.comparison.tree.len(), 1);
        assert_eq!(s.comparison.tree[0].path, std::path::Path::new("b.txt"));
    });
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    scope(cx);
    cx.simulate_keystrokes("cmd-k");
    cx.simulate_input("only visible");
    cx.run_until_parked();
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 0));
    assert_eq!(
        git(&root, &["show", "--pretty=", "--name-only", "HEAD"]),
        b"a.txt\n"
    );
    assert_eq!(git(&root, &["status", "--porcelain"]), b" M b.txt\n");
}

#[gpui::test]
fn reused_rename_source_checks_the_untracked_file(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    fs::write(root.join("b.txt"), git(&root, &["show", "HEAD:b.txt"])).unwrap();
    git(&root, &["mv", "b.txt", "a-renamed.txt"]);
    fs::write(root.join("b.txt"), "replacement\n").unwrap();
    let before = git(&root, &["status", "--porcelain"]);
    assert_eq!(before, b"R  b.txt -> a-renamed.txt\n?? b.txt\n");
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "check-file-0");
    cx.update(|_, cx| {
        let checked = &view.read(cx).sidebar_review.checked;
        assert_eq!(checked.len(), 1);
        assert!(
            checked.contains(std::path::Path::new("b.txt")),
            "{checked:?}"
        );
    });
    assert!(cx.debug_bounds("change-?-0").is_some());
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
}

#[gpui::test]
fn branch_picker_shows_tracking_counts_and_refreshes_without_moving_head(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let branch = "feature/long-name-with-many-components-for-review";
    git(&root, &["branch", "-m", branch]);
    git(&root, &["remote", "add", "origin", "."]);
    let upstream = "refs/remotes/origin/topic";
    git(&root, &["update-ref", upstream, "base"]);
    git(&root, &["branch", "--set-upstream-to=origin/topic"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    let badge = win
        .debug_bounds("branch-ahead-1")
        .expect("one local commit");
    assert!(win.debug_bounds("branch-behind-1").is_none());
    win.simulate_click(badge.center(), Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Branches));
    win.simulate_keystrokes("escape");
    let refresh = |win: &mut gpui::VisualTestContext| {
        click(win, "refresh");
        poll_until(&view, win, |s| !s.busy);
    };
    let commit = |parent: &str| {
        let id = git(
            &root,
            &[
                "commit-tree",
                "HEAD^{tree}",
                "-p",
                parent,
                "-m",
                "upstream change",
            ],
        );
        git(
            &root,
            &[
                "update-ref",
                upstream,
                std::str::from_utf8(&id).unwrap().trim(),
            ],
        );
    };
    commit("base");
    commit(upstream);
    refresh(win);
    for width in [790., 1400.] {
        win.simulate_resize(size(px(width), px(700.)));
        win.run_until_parked();
        let picker = win.debug_bounds("branch-picker").unwrap();
        let down = win.debug_bounds("branch-behind-2").unwrap();
        let up = win.debug_bounds("branch-ahead-1").unwrap();
        assert!(picker.left() < down.left() && down.right() <= up.left());
        assert!(up.right() <= picker.right());
        assert!(picker.right() < win.debug_bounds("toolbar-separator").unwrap().left());
        assert!(win.debug_bounds("settings").unwrap().right() <= px(width));
    }
    commit("HEAD");
    refresh(win);
    assert!(win.debug_bounds("branch-behind-1").is_some());
    git(&root, &["update-ref", upstream, "HEAD"]);
    refresh(win);
    win.update(|_, cx| {
        let t = view
            .read(cx)
            .snapshot
            .as_ref()
            .unwrap()
            .review
            .tracking
            .as_ref()
            .unwrap();
        assert_eq!((t.behind, t.ahead), (0, 0));
    });
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn git_popup_motion_reverses_and_respects_reduced_motion(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = false));
    let advance = |win: &mut gpui::VisualTestContext, ms| {
        win.executor().advance_clock(Duration::from_millis(ms));
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
    };
    let opacity = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).motion.git_sheet.opacity)
    };
    click(win, "branch-picker");
    advance(win, 60);
    assert!((0.3..0.6).contains(&opacity(win)));
    assert!(win.debug_bounds("git-sheet-transition").is_some());
    advance(win, 180);
    assert_eq!(opacity(win), 1.);
    click(win, "branch-action-0");
    advance(win, 45);
    assert_eq!(opacity(win), 1.);
    win.update(|_, cx| assert!((0.1..0.5).contains(&view.read(cx).motion.git_dialog.opacity)));
    advance(win, 160);
    win.simulate_keystrokes("escape");
    advance(win, 40);
    assert!(win.debug_bounds("git-dialog-transition").is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.dialog == Dialog::None && s.overlay == Overlay::Branches);
    });
    advance(win, 150);
    win.simulate_click(point(px(38.), px(600.)), Modifiers::default());
    advance(win, 45);
    assert!(win.debug_bounds("git-sheet-transition").is_some());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    let midway = opacity(win);
    assert!((0.3..0.7).contains(&midway));
    click(win, "branch-picker");
    assert!((opacity(win) - midway).abs() < 0.01);
    advance(win, 25);
    assert!(opacity(win) > midway);
    advance(win, 180);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    assert_eq!(opacity(win), 0.);
    click(win, "branch-picker");
    assert_eq!(opacity(win), 1.);
    win.simulate_keystrokes("escape");
    assert_eq!(opacity(win), 0.);
}

#[gpui::test]
fn ref_menus_reuse_order_until_filter_fold_or_refresh(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let head = git(&root, &["rev-parse", "HEAD"]);
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    let rows = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.update(cx, |s, cx| s.branch_rows(cx)))
    };
    click(win, "branch-picker");
    let full = rows(win);
    assert_eq!(full.entries[1].as_ref().unwrap().name, "refs/heads/main");
    win.simulate_keystrokes("down up");
    assert!(Arc::ptr_eq(&rows(win), &full));
    click(win, "branch-entry-0");
    assert_eq!(rows(win).entries.iter().flatten().count(), 0);
    click(win, "branch-entry-0");
    assert_eq!(rows(win).entries.iter().flatten().count(), 2);
    win.simulate_keystrokes("escape");
    click(win, "branch-picker");
    win.simulate_input("base");
    assert_eq!(rows(win).entries.iter().flatten().count(), 1);
    win.simulate_keystrokes("escape");
    click(win, "direct-compare");
    let refs = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.update(cx, |s, cx| s.compare_refs(cx)))
    };
    let first = refs(win);
    assert_eq!(first.len(), 1);
    assert!(Arc::ptr_eq(&refs(win), &first));
    win.simulate_keystrokes("escape");
    git(&root, &["branch", "second", "base"]);
    click(win, "refresh");
    poll_until(&view, win, |s| {
        s.snapshot.as_ref().is_some_and(|snap| snap.refs.len() == 3)
    });
    click(win, "direct-compare");
    assert_eq!(refs(win).len(), 2);
    win.simulate_keystrokes("escape");
    click(win, "branch-picker");
    assert_eq!(rows(win).entries.iter().flatten().count(), 3);
    win.simulate_keystrokes("escape");
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}
