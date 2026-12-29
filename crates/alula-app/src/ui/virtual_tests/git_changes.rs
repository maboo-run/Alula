//! Working-tree review and merge interactions in isolated Git repositories.
use super::compare::{git, repository};
use super::*;
use gpui::EntityInputHandler;
use std::{fs, path::Path, process::Command};

#[gpui::test]
fn changes_rollback_from_row_and_batch(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    fs::write(root.join("new.txt"), "keep").unwrap();
    let original = fs::read(&file).unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "read-change-1");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "keep");
    let position = cx.debug_bounds("read-change-0").unwrap().center();
    cx.simulate_mouse_down(position, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(position, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    assert_eq!(fs::read(&file).unwrap(), original);
    click(cx, "check-file-0");
    click(cx, "rollback-checked");
    cx.run_until_parked();
    assert!(has_dialog(cx));
    answer_dialog(cx, "回滚文件");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 0));
    assert_eq!(
        fs::read(&file).unwrap(),
        git(&root, &["show", "HEAD:b.txt"])
    );
    assert_eq!(fs::read(root.join("new.txt")).unwrap(), b"keep");
}

#[gpui::test]
fn checkboxes_are_always_visible_and_only_select_matching_paths(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("match-a.txt"), "index").unwrap();
    git(&root, &["add", "match-a.txt"]);
    fs::write(root.join("match-a.txt"), "work").unwrap();
    fs::write(root.join("match-b.txt"), "new").unwrap();
    let index = git(&root, &["diff", "--cached", "--binary"]);
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    let key = cx.update(|_, cx| view.read(cx).session.key());
    let header = |cx: &mut gpui::VisualTestContext| {
        let all = cx.debug_bounds("check-all-files").expect("全选");
        assert!(cx.debug_bounds("batch-mode").is_none());
        let stage = cx.debug_bounds("stage-checked").unwrap();
        let panel = cx.debug_bounds("sidebar-pane").unwrap();
        assert!(all.size.width >= px(12.) && all.size.height >= px(12.));
        assert!(
            all.left() >= panel.left()
                && all.right() < stage.left()
                && stage.right() <= panel.right()
        );
        assert!(all.bottom() < cx.debug_bounds("change-filter").unwrap().top());
        all.left()
    };
    let original = header(cx);
    assert_eq!(cx.debug_bounds("check-file-0").unwrap().left(), original);
    let first = cx.debug_bounds("read-change-0").unwrap();
    click(cx, "check-file-0");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("read-change-0").unwrap(), first);
    click(cx, "check-file-0");
    click(cx, "change-filter");
    cx.simulate_input("match-");
    cx.run_until_parked();
    click(cx, "check-all-files");
    cx.run_until_parked();
    assert_eq!(header(cx), original);
    assert_eq!(cx.debug_bounds("check-file-0").unwrap().left(), original);
    let checked = |cx: &mut gpui::VisualTestContext, expected: &[&str]| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.content_loaded && !s.busy && s.session.accepts(&key));
            assert_eq!(s.sidebar_review.checked.len(), expected.len());
            assert!(
                expected
                    .iter()
                    .all(|p| s.sidebar_review.checked.contains(Path::new(p)))
            );
        });
    };
    checked(cx, &["match-a.txt", "match-b.txt"]);
    click(cx, "change-filter");
    cx.simulate_input("a");
    cx.run_until_parked();
    click(cx, "check-all-files");
    checked(cx, &["match-b.txt"]);
    assert!(cx.debug_bounds("clear-checked").is_some());
    click(cx, "commit-message");
    cx.simulate_input("hidden checks must not commit the index");
    cx.run_until_parked();
    for submit in ["sidebar-commit", "commit-review-push"] {
        click(cx, submit);
        cx.run_until_parked();
        checked(cx, &["match-b.txt"]);
    }
    click(cx, "clear-checked");
    checked(cx, &[]);
    click(cx, "change-filter");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.run_until_parked();
    click(cx, "check-all-files");
    checked(cx, &["b.txt", "match-a.txt", "match-b.txt"]);
    click(cx, "check-all-files");
    checked(cx, &[]);
    click(cx, "change-filter");
    cx.simulate_input("nothing-matches");
    cx.run_until_parked();
    click(cx, "check-all-files");
    checked(cx, &[]);
    click(cx, "clear-filter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).change_rows("").entries.len(), 4));
    click(cx, "check-all-files");
    checked(cx, &["b.txt", "match-a.txt", "match-b.txt"]);
    click(cx, "check-all-files");
    click(cx, "group-working");
    click(cx, "check-all-files");
    checked(cx, &["match-a.txt"]);
    click(cx, "group-working");
    click(cx, "check-file-1");
    checked(cx, &[]);
    assert_eq!(git(&root, &["diff", "--cached", "--binary"]), index);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn changes_filter_and_hunk_scope(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    let changed = fs::read_to_string(&file)
        .unwrap()
        .replace("line 180\n", "    末尾\n");
    fs::write(&file, &changed).unwrap();
    fs::write(root.join("other.txt"), "outside").unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.review.starts.len() == 2
    });
    click(cx, "change-filter");
    cx.simulate_input("other");
    cx.run_until_parked();
    click(cx, "check-all-files");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(!view.read(cx).busy && view.read(cx).change_counts().1 == 0));
    click(cx, "stage-checked");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 1));
    assert_eq!(
        git(&root, &["diff", "--cached", "--name-only"]),
        b"other.txt\n"
    );
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    click(cx, "read-change-0");
    poll_until(&view, cx, |s| s.content_loaded && s.staged);
    click(cx, "stage-current");
    poll_until(&view, cx, |s| {
        !s.busy && s.change_counts() == (2, 0) && s.content_loaded
    });
    click(cx, "change-filter");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.run_until_parked();
    click(cx, "read-change-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.review.starts.len() == 2
    });
    let blank = cx.debug_bounds("diff-0").unwrap();
    cx.simulate_click(
        point(blank.left() + px(45.), blank.center().y),
        Modifiers::default(),
    );
    cx.update(|_, cx| assert!(view.read(cx).selected_hunks.is_empty()));
    let trigger = cx.debug_bounds("hunk-menu").unwrap().center();
    cx.simulate_mouse_move(trigger, None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(850));
    cx.run_until_parked();
    cx.update(|w, _| assert!(w.has_visible_tooltip()));
    click(cx, "hunk-menu");
    cx.simulate_mouse_move(trigger, None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(850));
    cx.run_until_parked();
    cx.update(|w, _| assert!(!w.has_visible_tooltip()));
    cx.simulate_keystrokes("down enter");
    cx.simulate_keystrokes("f7");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_index, 1);
        assert!(s.selected_hunks.contains(&0));
    });
    click(cx, "hunk-menu");
    cx.simulate_keystrokes("down down enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).selected_hunks.len(), 2));
    click(cx, "hunk-menu");
    cx.simulate_keystrokes("down down enter");
    cx.update(|_, cx| assert!(view.read(cx).selected_hunks.is_empty()));
    click(cx, "diff-layout");
    click(cx, "cell-1-182");
    cx.simulate_keystrokes("cmd-c");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "    末尾"
        )
    });
    click(cx, "hunk-menu");
    cx.simulate_keystrokes("down down down enter");
    poll_until(&view, cx, |s| {
        !s.busy && s.change_counts() == (2, 1) && s.content_loaded
    });
    let indexed = String::from_utf8(git(&root, &["show", ":b.txt"])).unwrap();
    assert!(indexed.contains("    末尾") && !indexed.starts_with("local"));
    assert_eq!(fs::read_to_string(file).unwrap(), changed);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_rows("").entries.len(), 3);
        assert_eq!(s.visible_changes(cx).len(), 2);
    });
    click(cx, "scope-staged");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.staged && s.content.contains("末尾")
    });
    click(cx, "scope-working");
    poll_until(&view, cx, |s| {
        s.content_loaded && !s.staged && s.content.starts_with("local")
    });
    assert_eq!(git(&root, &["show", ":b.txt"]), indexed.as_bytes());
    change_menu(cx, "read-change-0", "down enter");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 1));
    assert_eq!(git(&root, &["show", ":b.txt"]), changed.as_bytes());
}

#[gpui::test]
fn project_switch_cannot_turn_a_checked_draft_into_an_index_commit(cx: &mut TestAppContext) {
    let (repo, second) = (repository(), repository());
    let root = repo.path().canonicalize().unwrap();
    let other = second.path().canonicalize().unwrap();
    fs::write(root.join("staged.txt"), "unrelated").unwrap();
    git(&root, &["add", "staged.txt"]);
    let index = git(&root, &["diff", "--cached", "--binary"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "check-file-0");
    click(cx, "commit-message");
    cx.simulate_input("only b");
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(other.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    let back = |cx: &mut gpui::VisualTestContext| {
        click(cx, "project-label-0");
        poll_until(&view, cx, |s| {
            s.page == Page::Changes && s.content_loaded && !s.sidebar_review.verifying && !s.busy
        });
        cx.update(|_, cx| assert_eq!(view.read(cx).composer.read(cx).value().as_str(), "only b"));
    };
    back(cx);
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .sidebar_review
                .checked
                .contains(Path::new("b.txt"))
        )
    });
    click(cx, "project-label-1");
    fs::write(root.join("b.txt"), "changed while away").unwrap();
    back(cx);
    cx.update(|_, cx| assert!(view.read(cx).sidebar_review.checked.is_empty()));
    for id in ["sidebar-commit", "commit-review-push"] {
        click(cx, id);
        cx.run_until_parked();
        cx.update(|_, cx| assert!(!view.read(cx).busy && view.read(cx).overlay == Overlay::None));
    }
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["diff", "--cached", "--binary"]), index);
    click(cx, "check-file-0");
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (0, 1));
    assert_eq!(git(&root, &["show", "HEAD:b.txt"]), b"changed while away");
    assert_eq!(git(&root, &["diff", "--cached", "--binary"]), index);
}

#[gpui::test]
fn checked_files_are_local_and_commit_only_checked_paths(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("other.txt"), "staged elsewhere").unwrap();
    git(&root, &["add", "other.txt"]);
    fs::write(root.join("new.txt"), "new").unwrap();
    let index = git(&root, &["diff", "--cached", "--binary"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    let key = cx.update(|_, cx| view.read(cx).session.key());
    assert!(
        cx.debug_bounds("change-bg-0").unwrap().bottom()
            < cx.debug_bounds("change-bg-1").unwrap().top()
    );
    for (id, n) in [
        ("check-file-0", 1),
        ("check-all-files", 3),
        ("check-all-files", 0),
        ("check-file-0", 1),
        ("check-file-1", 2),
    ] {
        click(cx, id);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(!s.busy && s.content_loaded && s.session.accepts(&key));
            assert_eq!(s.sidebar_review.checked.len(), n);
        });
        assert_eq!(git(&root, &["diff", "--cached", "--binary"]), index);
        assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    }
    cx.simulate_keystrokes("cmd-k");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None));
    cx.simulate_input("only two");
    cx.run_until_parked();
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (0, 1));
    assert_eq!(
        git(&root, &["show", "--pretty=", "--name-only", "HEAD"]),
        b"b.txt\nnew.txt\n"
    );
    assert_eq!(git(&root, &["diff", "--cached", "--binary"]), index);
}

fn change_menu(cx: &mut gpui::VisualTestContext, row: &'static str, keys: &str) {
    let p = cx.debug_bounds(row).unwrap().center();
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

#[gpui::test]
fn changes_context_stages_only_target_and_shows_status_after_name(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("new.txt"), "new").unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    assert!(cx.debug_bounds("read-count").is_none());
    for (name, badge) in [
        ("change-name-0", "change-M-0"),
        ("change-name-1", "change-?-1"),
    ] {
        let label = cx.debug_bounds(name).unwrap();
        let status = cx.debug_bounds(badge).unwrap();
        assert!(status.left() >= label.right());
    }
    click(cx, "check-file-0");
    change_menu(cx, "read-change-1", "down enter");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 1));
    assert_eq!(
        git(&root, &["diff", "--cached", "--name-only"]),
        b"new.txt\n"
    );
    choose_status(cx, "down down down enter");
    change_menu(cx, "read-change-0", "down enter");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (2, 0));
    assert!(git(&root, &["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(fs::read(root.join("new.txt")).unwrap(), b"new");
}

fn choose_status(cx: &mut gpui::VisualTestContext, keys: &str) {
    click(cx, "status-filter");
    cx.run_until_parked();
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

#[gpui::test]
fn merge_real_file_scroll_save_reopen(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    let base = fs::read_to_string(&path).unwrap();
    git(&root, &["commit", "-qam", "initial copy"]);
    git(&root, &["config", "merge.conflictStyle", "diff3"]);
    git(&root, &["switch", "-qc", "codex/incoming"]);
    let incoming = base
        .replace("line 6\n", "incoming 6\n")
        .replace("line 150\n", "incoming 150\n")
        .replace("line 70\n", "incoming only\nline 70\n");
    fs::write(&path, &incoming).unwrap();
    git(
        &root,
        &[
            "commit",
            "--author=Sender <sender@example.com>",
            "-qam",
            "incoming",
        ],
    );
    git(&root, &["switch", "-q", "main"]);
    let current = base
        .replace("line 6\n", "ours 6\n")
        .replace("line 150\n", "ours 150\n");
    fs::write(&path, &current).unwrap();
    git(&root, &["commit", "-qam", "current"]);
    let merge = Command::new("git")
        .current_dir(&root)
        .args(["merge", "--no-commit", "codex/incoming"])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    let unmerged = git(&root, &["ls-files", "-u"]);
    assert_eq!(unmerged.split(|c| *c == b'\n').count(), 4);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && s.selected_conflict());
    choose_status(cx, "down down enter");
    assert!(cx.debug_bounds("read-change-0").is_some());
    choose_status(cx, "down down down enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("clear-filter").is_some());
    cx.update(|_, cx| assert!(view.read(cx).visible_changes(cx).is_empty()));
    choose_status(cx, "down down enter");
    click(cx, "resolve");
    poll_until(&view, cx, |s| s.editing_conflict);
    for (pane, col) in [("merge-left", 0), ("merge-right", 2), ("merge-result", 1)] {
        change_menu(cx, pane, "down enter");
        poll_until(&view, cx, |s| {
            s.merge.as_ref().unwrap().authors.rows[col].is_some()
        });
        assert!(
            cx.debug_bounds(["merge-authors-0", "merge-authors-1", "merge-authors-2"][col])
                .is_some()
        );
        cx.update(|_, cx| {
            let d = view.read(cx).merge.as_ref().unwrap();
            let rows = d.authors.rows[col].as_ref().unwrap();
            assert_eq!(
                rows.get(
                    incoming
                        .lines()
                        .position(|line| line == "incoming 6")
                        .unwrap()
                )
                .unwrap()
                .author,
                if col == 2 { "Sender" } else { "Review" }
            );
        });
        let lane = ["merge-authors-0", "merge-authors-1", "merge-authors-2"][col];
        let author = cx.debug_bounds(lane).unwrap().center();
        cx.simulate_mouse_move(author, None, Modifiers::default());
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(850));
        cx.run_until_parked();
        assert!(
            cx.debug_bounds(["merge-tip-0", "merge-tip-1", "merge-tip-2"][col])
                .is_some(),
            "merge tip {col}"
        );
        if col == 1 {
            click(cx, "merge-theirs-0");
            poll_until(&view, cx, |s| {
                s.merge.as_ref().unwrap().authors.rows[1].is_some()
            });
            cx.update(|_, cx| {
                let d = view.read(cx).merge.as_ref().unwrap();
                let n = d
                    .session
                    .document()
                    .lines()
                    .position(|l| l == "incoming 6")
                    .unwrap();
                assert_eq!(
                    d.authors.rows[1].as_ref().unwrap().get(n).unwrap().author,
                    "Sender"
                );
            });
            cx.simulate_keystrokes("cmd-z");
            cx.run_until_parked();
        }
        change_menu(cx, lane, "escape");
        assert!(cx.debug_bounds(lane).is_some());
        let before_close = cx.debug_bounds(pane).unwrap().size.width;
        change_menu(cx, lane, "down enter");
        cx.update(|_, cx| assert!(!view.read(cx).merge.as_ref().unwrap().authors.visible[col]));
        assert!(cx.debug_bounds(pane).unwrap().size.width > before_close);
    }
    let tops = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            [&s.source_left, &s.editor, &s.source_right].map(|r| r.read(cx).scroll_top())
        })
    };
    let wheel = |cx: &mut gpui::VisualTestContext, id: &'static str, dx, dy, phase| {
        let position = cx.debug_bounds(id).unwrap().center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            touch_phase: phase,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            [&s.source_left, &s.editor, &s.source_right].map(|r| r.read(cx).code_scroll().x)
        })
    };
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.source_left.read(cx).value().as_ref(), current);
        assert_eq!(s.source_right.read(cx).value().as_ref(), incoming);
        assert!(s.editor.read(cx).value().contains("incoming only"));
        assert!(!s.unsaved_edits(cx));
    });
    let worktree = fs::read(&path).unwrap();
    for (id, expected) in [
        ("merge-file-ours", &current),
        ("merge-file-theirs", &incoming),
    ] {
        click(cx, id);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.editor.read(cx).value().as_ref(), expected);
            assert_eq!(s.merge.as_ref().unwrap().session.remaining(), 0);
        });
        assert!(cx.debug_bounds("merge-complete").is_some());
        assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
        assert_eq!(fs::read(&path).unwrap(), worktree);
    }
    cx.simulate_keystrokes("cmd-z cmd-z");
    cx.update(|_, cx| assert!(!view.read(cx).unsaved_edits(cx)));
    click(cx, "merge-theirs-0");
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).merge.as_ref().unwrap().session.remaining(), 2));
    cx.simulate_keystrokes("shift-cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).merge.as_ref().unwrap().session.remaining(), 1));
    use TouchPhase::{Ended, Moved, Started};
    let zero = [px(0.); 3];
    assert_eq!(wheel(cx, "merge-right", -19., -157., Started), zero);
    let a = tops(cx);
    assert!(a[0] > px(0.) && a[0] == a[1] && a[1] == a[2], "{a:?}");
    assert_eq!(wheel(cx, "merge-right", -80., -7., Moved), zero);
    let b = tops(cx);
    assert!(b[0] > a[0] && b[1] == b[0] && b[2] == b[0]);
    assert_eq!(wheel(cx, "merge-right", -45., 0., Ended), zero);
    assert_eq!(tops(cx), b);
    assert!(cx.debug_bounds("merge-sync").is_none());
    let x = wheel(cx, "merge-result", -95.5, -12., Started);
    assert!(x[0] > px(0.) && x[0] == x[1] && x[1] == x[2], "{x:?}");
    assert_eq!(tops(cx), b);
    let back = wheel(cx, "merge-left", 45., 85., Moved);
    assert!(back[0] < x[0] && back[0] == back[1] && back[1] == back[2]);
    assert_eq!(tops(cx), b);
    assert_eq!(wheel(cx, "merge-left", 0., -65., Ended), back);
    assert_eq!(wheel(cx, "merge-left", 0., -21., Moved), back);
    assert_eq!(tops(cx), b);
    // The same delta is a fresh vertical gesture after the idle interval.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    assert_eq!(wheel(cx, "merge-left", 0., -21., Moved), back);
    assert_eq!(tops(cx), b.map(|y| y + px(21.)));
    assert_eq!(wheel(cx, "merge-left", 0., 21., Moved), back);
    assert_eq!(tops(cx), b);
    assert_eq!(wheel(cx, "merge-left", 8., 125., Started), back);
    let up = tops(cx);
    assert!(up[0] < b[0] && up[0] == up[1] && up[1] == up[2]);
    click(cx, "merge-ignore-ours-0");
    cx.run_until_parked();
    assert_eq!(tops(cx), up);
    assert_eq!(wheel(cx, "merge-result", 0., 0., Moved), back);
    click(cx, "merge-restore-ours-0");
    cx.run_until_parked();
    assert_eq!(tops(cx), up);
    assert_eq!(wheel(cx, "merge-right", 500., -31., Started), zero);
    assert_eq!(tops(cx), up);
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    let c = tops(cx);
    assert!(c.iter().all(|&y| y > px(1500.)), "{c:?}");
    let before_x = wheel(cx, "merge-result", -78., 0., Started);
    assert!(before_x[1] > px(0.));
    let right = cx.debug_bounds("merge-right").unwrap();
    let pos = point(right.left() + px(85.), right.center().y);
    cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down down enter");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).has_any_edits(cx)));
    click(cx, "merge-tab");
    cx.run_until_parked();
    assert_eq!(tops(cx), c);
    assert_eq!(wheel(cx, "merge-result", 0., 0., Ended), before_x);
    cx.update(|_, cx| {
        let s = view.read(cx);
        let m = &s.merge.as_ref().unwrap().session;
        assert!(s.editing_conflict && m.current() == 1 && m.remaining() == 1 && m.can_undo());
    });
    assert_eq!(fs::read(&path).unwrap(), worktree);
    assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
    // Closing the final source tab returns to the same in-progress merge.
    let tab = cx.debug_bounds("tab-container-0").unwrap();
    cx.simulate_click(tab.center(), Modifiers::default());
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).reading.tabs.paths().len(), 1));
    click(cx, "close-tab-0");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).editing_conflict));
    assert_eq!(tops(cx), c);
    assert_eq!(wheel(cx, "merge-result", 0., 0., Ended), before_x);
    let arrow = cx.debug_bounds("merge-theirs-1").unwrap();
    assert!(cx.debug_bounds("merge-right").unwrap().top() < arrow.top());
    cx.simulate_keystrokes("shift-f7");
    click(cx, "merge-ignore-ours-0");
    click(cx, "save-only");
    poll_until(&view, cx, |s| {
        !s.busy
            && !s.editing_conflict
            && s.content_loaded
            && s.content.contains("incoming 6")
            && !s.content.contains("ours 6")
    });
    assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
    assert_eq!(
        fs::read_to_string(&path)
            .unwrap()
            .matches("<<<<<<<")
            .count(),
        1
    );
    click(cx, "resolve");
    poll_until(&view, cx, |s| s.editing_conflict);
    cx.run_until_parked();
    assert!(cx.debug_bounds("merge-restore-ours-0").is_some());
    cx.simulate_keystrokes("f7");
    click(cx, "merge-ours-1");
    click(cx, "merge-theirs-1");
    click(cx, "save-only");
    poll_until(&view, cx, |s| {
        !s.busy
            && !s.editing_conflict
            && s.content_loaded
            && s.selected_conflict()
            && !s.content.contains("<<<<<<<")
    });
    assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
    assert!(cx.debug_bounds("stage-resolution").is_some());
    let saved = fs::read(&path).unwrap();
    fs::write(&path, "external change").unwrap();
    click(cx, "check-all-files");
    click(cx, "stage-checked");
    poll_until(&view, cx, |s| {
        !s.busy
            && matches!(
                s.feedback,
                Some(super::super::operation_banner::Failure::Git(_))
            )
    });
    assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
    assert_eq!(fs::read(&path).unwrap(), b"external change");
    fs::write(&path, saved).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| {
        !s.busy && s.content_loaded && s.content.contains("incoming 150")
    });
    change_menu(cx, "read-change-0", "down enter");
    poll_until(&view, cx, |s| {
        !s.busy && !s.editing_conflict && !s.selected_conflict()
    });
    let expected = incoming.replace("incoming 150\n", "ours 150\nincoming 150\n");
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    assert_eq!(git(&root, &["show", ":b.txt"]), expected.as_bytes());
    assert!(git(&root, &["ls-files", "-u"]).is_empty());
}

#[gpui::test]
fn changes_status_filters_intersect_paths_and_limit_actions(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("mixed.txt"), "index").unwrap();
    git(&root, &["add", "mixed.txt"]);
    fs::write(root.join("mixed.txt"), "work").unwrap();
    fs::write(root.join("fresh.txt"), "new").unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    let key = cx.update(|_, cx| view.read(cx).session.key());
    for width in [230., 420., 284.] {
        click(cx, "sidebar-toggle");
        cx.update(|_, cx| view.update(cx, |s, _| s.settings.sidebar_width = width));
        click(cx, "sidebar-toggle");
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("sidebar-pane").unwrap().size.width,
            px(width - 6.)
        );
        let all = cx.debug_bounds("check-all-files").unwrap();
        let row = cx.debug_bounds("check-file-0").unwrap();
        assert_eq!(all.left(), row.left());
        assert!(all.size.width >= px(12.) && row.size.width >= px(12.));
        let search = cx.debug_bounds("change-filter").unwrap();
        let button = cx.debug_bounds("status-filter").unwrap();
        let pane = cx.debug_bounds("sidebar-pane").unwrap();
        assert!((button.center().y - search.center().y).abs() <= px(1.));
        assert!(button.left() >= search.right() + px(3.) && button.right() <= pane.right());
        assert!(search.size.width >= px(105.));
    }
    let search = cx.debug_bounds("change-filter").unwrap();
    choose_status(cx, "down down escape");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_rows("").entries.len(), 4);
        assert_eq!(s.visible_changes(cx).len(), 3);
    });
    for (keys, count, staged) in [
        ("down down down down enter", 2, false),
        ("down down down down down enter", 1, false),
        ("down down down enter", 1, true),
        ("down down enter", 0, false),
    ] {
        choose_status(cx, keys);
        assert_eq!(cx.debug_bounds("change-filter").unwrap(), search);
        cx.update(|_, cx| {
            let s = view.read(cx);
            let rows = &s.change_rows("").entries;
            assert_eq!(rows.len(), count);
            assert!(rows.iter().all(|e| e.staged == staged));
            assert!(s.session.accepts(&key));
        });
        assert!(
            cx.debug_bounds(if count == 0 {
                "clear-filter"
            } else {
                "read-change-0"
            })
            .is_some()
        );
    }
    click(cx, "clear-filter");
    choose_status(cx, "down down down enter");
    click(cx, "check-all-files");
    click(cx, "rollback-checked");
    cx.run_until_parked();
    assert!(!has_dialog(cx));
    choose_status(cx, "down down down down down enter");
    click(cx, "change-filter");
    cx.simulate_input("mixed");
    cx.run_until_parked();
    assert!(cx.debug_bounds("clear-filter").is_some());
    cx.update(|_, cx| assert!(view.read(cx).visible_changes(cx).is_empty()));
    click(cx, "check-all-files");
    click(cx, "change-filter");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.run_until_parked();
    click(cx, "check-all-files");
    cx.update(|_, cx| assert_eq!(view.read(cx).sidebar_review.checked.len(), 2));
    click(cx, "stage-checked");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (2, 2));
    assert_eq!(git(&root, &["show", ":mixed.txt"]), b"index");
    assert_eq!(fs::read(root.join("mixed.txt")).unwrap(), b"work");
    choose_status(cx, "down enter");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_rows("").entries.len(), 4);
        assert_eq!(s.visible_changes(cx).len(), 3);
    });
    choose_status(cx, "down down down enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).change_rows("").entries.len(), 2));
    choose_status(cx, "down down down enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).change_rows("").entries.len(), 2));
    choose_status(cx, "down enter");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_rows("").entries.len(), 4);
        assert_eq!(s.visible_changes(cx).len(), 3);
    });
}

#[gpui::test]
fn review_symbol_clicks_keep_merge_and_diff_snapshots(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["commit", "-qam", "local"]);
    let file = root.join("entry.go");
    let extra = format!(
        "{}func DeepLink() int {{ return Helper() }}\n// {}\n{}",
        "// pad\n".repeat(70),
        "x".repeat(200),
        "// tail\n".repeat(40)
    );
    let source = |name: &str| {
        format!(
            "package demo\nfunc {name}() int {{ /* a long expression that spans several visual lines in a narrow pane */ return Helper() }}\nfunc Main() int {{ return {name}() }}\ntype Runner interface {{ Run() }}\ntype Job struct{{}}\nfunc (Job) Run() {{}}\ntype Card struct {{ Caption string }}\nfunc NewCard() Card {{ return Card{{Caption: \"ok\"}} }}\nfunc Draw(c Card) string {{\n return c.Caption\n}}\n{extra}"
        )
    };
    fs::write(root.join("go.mod"), "module demo\ngo 1.19\n").unwrap();
    fs::write(
        root.join("helper.go"),
        "package demo\nfunc Helper() int { return 1 }\n",
    )
    .unwrap();
    fs::write(&file, source("Previous")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "first"]);
    fs::write(&file, source("Current")).unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("Current")
    });
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    let check = |cx: &mut gpui::VisualTestContext, file: &str, expected: &str| {
        poll_until(&view, cx, |s| {
            s.page == Page::Code && s.content_loaded && !s.editing_conflict
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.overlay == Overlay::None && s.reading.preview.is_none());
            assert!(s.reading.tabs.paths().contains(&Path::new(file).to_owned()));
            assert_eq!(s.selected.as_deref(), Some(Path::new(file)));
            let row = s.reader.read(cx).cursor_position().line as usize;
            assert!(
                s.content.lines().nth(row).unwrap().contains(expected),
                "{row} expected {expected}"
            );
        });
        assert!(cx.debug_bounds("merge-tab").is_some());
        click(cx, "merge-tab");
        cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).editing_conflict));
    };
    for (cell, index) in [("cell-0-3", 0), ("cell-1-3", 1)] {
        let rect = cx.debug_bounds(cell).unwrap();
        let x = cx.debug_bounds(["text-0", "text-1"][index]).unwrap().left();
        let word = point(x + px(202.), rect.center().y);
        cx.simulate_mouse_move(word, None, cmd);
        cx.run_until_parked();
        assert!(cx.debug_bounds("symbol-pointer").unwrap().contains(&word));
        assert!(cx.debug_bounds("symbol-underline").unwrap().top() > word.y);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        let underline = cx.debug_bounds("symbol-underline").expect("review symbol");
        assert!(underline.left() < word.x && underline.right() > word.x);
        assert!(underline.top() > word.y && underline.bottom() <= rect.bottom());
        cx.update(|_, cx| {
            let s = view.read(cx);
            let preview = s.reading.hover.as_ref().unwrap().preview.as_ref().unwrap();
            assert!(preview.signature.contains(["Previous", "Current"][index]));
            assert!(s.selected_hunks.is_empty() && s.reading.review.is_none());
        });
        cx.simulate_click(word, cmd);
        poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.overlay == Overlay::None);
            assert_eq!(s.selected.as_deref(), Some(Path::new("entry.go")));
            assert_eq!(s.content, source("Current"));
            assert_eq!(s.reader.read(cx).cursor_position().line, 1);
        });
        click(cx, "navigate-back");
        poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    }
    let rect = cx.debug_bounds("cell-0-3").unwrap();
    cx.simulate_click(point(rect.right() - px(12.), rect.center().y), cmd);
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.reading.review.is_none() && s.selected_hunks.is_empty());
    });
    let ours = source("Current");
    let theirs = source("Incoming");
    let contents = format!(
        "package demo\n<<<<<<< HEAD\n{}=======\n{}>>>>>>> other\n",
        &ours[13..],
        &theirs[13..]
    );
    fs::write(&file, &contents).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| {
        !s.busy && s.content_loaded && s.content == contents
    });
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.start_merge(
                alula_core::ConflictVersions {
                    ours: Some(ours.into_bytes()),
                    theirs: Some(theirs.into_bytes()),
                    base: None,
                },
                w,
                cx,
            )
        })
    });
    cx.run_until_parked();
    click(cx, "merge-theirs-0");
    cx.run_until_parked();
    // Neither synthetic side exists in history. Even after the request
    // completes its lane must remain open, including below the last row.
    for (pane, lane, col) in [
        ("merge-left", "merge-authors-0", 0),
        ("merge-right", "merge-authors-2", 2),
    ] {
        change_menu(cx, pane, "down enter");
        poll_until(&view, cx, |s| {
            s.merge.as_ref().unwrap().authors.errors[col].is_some()
        });
        cx.update(|_, cx| assert!(view.read(cx).merge.as_ref().unwrap().authors.visible[col]));
        change_menu(cx, lane, "down enter");
        cx.update(|_, cx| assert!(!view.read(cx).merge.as_ref().unwrap().authors.visible[col]));
    }
    let at = |cx: &mut gpui::VisualTestContext, col: usize, token: &str, last: bool| {
        let bounds = cx
            .debug_bounds(["merge-left", "merge-result", "merge-right"][col])
            .unwrap();
        cx.update(|w, cx| {
            let s = view.read(cx);
            let input = [&s.source_left, &s.editor, &s.source_right][col].clone();
            input.update(cx, |r, cx| {
                let text = r.value();
                let start = if last {
                    text.rfind(token)
                } else {
                    text.find(token)
                }
                .unwrap()
                    + 2;
                let p = r
                    .bounds_for_range(start..start, bounds, w, cx)
                    .unwrap()
                    .center()
                    + point(px(0.), px(8.))
                    - r.code_scroll();
                assert!(
                    bounds.contains(&p)
                        && (start - 1..=start + 1).contains(&r.index_for_mouse_position(p)),
                    "{p:?} {start} {}",
                    r.index_for_mouse_position(p)
                );
                p
            })
        })
    };
    for (col, token) in [(0, "Current"), (1, "Incoming"), (2, "Incoming")] {
        let p = at(cx, col, token, true);
        cx.simulate_click(p, cmd);
        check(cx, "entry.go", &format!("func {token}"));
        let p = at(cx, col, token, false);
        cx.simulate_click(p, cmd);
        check(cx, "entry.go", &format!("return {token}"));
    }
    let p = at(cx, 2, "Incoming", true);
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down down enter");
    check(cx, "entry.go", "return Incoming");
    let p = at(cx, 2, "Runner", false);
    cx.simulate_click(p, Modifiers { alt: true, ..cmd });
    check(cx, "entry.go", "type Job");
    let p = at(cx, 2, "Run()", true);
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    click(cx, "menu-interface");
    check(cx, "entry.go", "type Runner");
    for token in ["Card", "Caption"] {
        let p = at(cx, 0, token, true);
        cx.simulate_click(p, cmd);
        check(cx, "entry.go", "type Card");
    }
    // Multiple references still require a choice. The selected location
    // replaces the main panel, and undo here cannot mutate the hidden draft.
    let p = at(cx, 1, "Caption", false);
    cx.simulate_click(p, cmd);
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx)
                .reading
                .candidates
                .as_ref()
                .unwrap()
                .targets
                .len(),
            2
        )
    });
    cx.simulate_keystrokes("down enter");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        let row = s.reader.read(cx).cursor_position().line as usize;
        assert!(
            s.content
                .lines()
                .nth(row)
                .unwrap()
                .contains("return c.Caption")
        );
    });
    cx.simulate_keystrokes("cmd-z");
    click(cx, "merge-tab");
    cx.run_until_parked();
    // A real hit on a continuation must still resolve against the draft's
    // original byte offset; parking and resuming should keep it wrapped.
    click(cx, "wrap-code");
    cx.run_until_parked();
    let position = cx.debug_bounds("merge-result").unwrap().center();
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(500.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    let p = at(cx, 1, "Helper", false);
    assert!(p.y > at(cx, 1, "Incoming", false).y);
    cx.simulate_click(p, cmd);
    check(cx, "helper.go", "func Helper");
    assert_eq!(at(cx, 1, "Helper", false), p);
    click(cx, "wrap-code");
    cx.run_until_parked();
    // Scroll both axes before a real modifier click, then compare each input.
    let offsets = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            [&s.source_left, &s.editor, &s.source_right].map(|input| input.read(cx).code_scroll())
        })
    };
    for delta in [point(px(0.), px(-1440.)), point(px(-42.), px(0.))] {
        let position = cx.debug_bounds("merge-right").unwrap().center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(delta),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    }
    let before = offsets(cx);
    assert!(
        before.iter().all(|p| p.x > px(0.) && p.y > px(1000.)),
        "{before:?}"
    );
    // Expanding the merge temporarily hides the sidebar. It must reopen
    // on the first toggle in the destination, and stay open on return.
    let width = cx.update(|_, cx| px(view.read(cx).settings.sidebar_width));
    click(cx, "expand-reader");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.reading_expanded);
        assert_eq!(s.motion.fraction, 0.);
    });
    let p = at(cx, 2, "Helper", true);
    cx.simulate_click(p, cmd);
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).selected.as_deref(),
            Some(Path::new("helper.go"))
        )
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.reading_expanded);
        assert_eq!(s.motion.fraction, 0.);
    });
    let full = cx.debug_bounds("file-tabs").unwrap().size.width;
    if cfg!(target_os = "macos") {
        click(cx, "sidebar-toggle");
    } else {
        cx.simulate_keystrokes("cmd-1");
    }
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).motion.fraction, 1.));
    assert_eq!(
        cx.debug_bounds("sidebar-pane").unwrap().size.width,
        width - px(6.)
    );
    let narrow = cx.debug_bounds("file-tabs").unwrap().size.width;
    assert_eq!(full - narrow, width);
    click(cx, "sidebar-toggle");
    assert_eq!(cx.debug_bounds("file-tabs").unwrap().size.width, full);
    cx.simulate_keystrokes("cmd-1");
    assert_eq!(cx.debug_bounds("file-tabs").unwrap().size.width, narrow);
    click(cx, "merge-tab");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).motion.fraction, 1.));
    assert_eq!(
        cx.debug_bounds("sidebar-pane").unwrap().size.width,
        width - px(6.)
    );
    assert_eq!(offsets(cx), before);
    // The same action works directly in the merge and restores its layout.
    let left = cx.debug_bounds("merge-left").unwrap();
    click(cx, "expand-reader");
    assert!(cx.debug_bounds("merge-left").unwrap().size.width > left.size.width);
    cx.simulate_keystrokes("cmd-1");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("merge-left").unwrap(), left);
    assert_eq!(offsets(cx), before);
    // Reopen from the tab strip, including a path shared with the merge.
    for name in ["entry.go", "helper.go"] {
        let i = cx.update(|_, cx| {
            view.read(cx)
                .reading
                .tabs
                .paths()
                .iter()
                .position(|p| p == Path::new(name))
                .unwrap()
        });
        let id = ["tab-container-0", "tab-container-1", "tab-container-2"][i];
        let pos = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(pos, Modifiers::default());
        poll_until(&view, cx, |s| {
            s.page == Page::Code
                && s.content_loaded
                && s.selected.as_deref() == Some(Path::new(name))
        });
        click(cx, "merge-tab");
        cx.run_until_parked();
        assert_eq!(offsets(cx), before);
    }
    let count = cx.update(|_, cx| view.read(cx).reading.tabs.paths().len());
    click(cx, "close-tab-0");
    cx.run_until_parked();
    assert_eq!(offsets(cx), before);
    cx.update(|_, cx| assert_eq!(view.read(cx).reading.tabs.paths().len(), count - 1));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.editing_conflict);
        assert_eq!(
            s.merge.as_ref().unwrap().session.output(),
            source("Incoming")
        );
    });
    // Keep merge controls separate from the scrollable strip even when the
    // user opted into multi-row tabs for ordinary source files.
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.wrap_tabs = true;
            for i in 0..8 {
                let name = format!("extra-long-configuration-parser-{i}.go");
                fs::write(root.join(&name), format!("// extra {i}")).unwrap();
                s.reading
                    .tabs
                    .open(Path::new(&name), crate::tabs::Open::Keep);
            }
            cx.notify();
        })
    });
    cx.run_until_parked();
    let strip = cx.debug_bounds("file-tabs").unwrap();
    let list = cx.debug_bounds("open-file-list").unwrap();
    assert!(strip.size.height <= px(40.) && strip.right() <= list.left());
    assert!(list.right() <= cx.debug_bounds("expand-reader").unwrap().left());
    click(cx, "open-file-list");
    cx.simulate_keystrokes("up enter");
    poll_until(&view, cx, |s| {
        s.page == Page::Code && s.content_loaded && s.content == "// extra 7"
    });
    click(cx, "open-file-list");
    click(cx, "file-list-merge");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).editing_conflict));
    assert_eq!(offsets(cx), before);
    // The right-hand layout must keep merge controls outside the tab
    // scrollport, including when expanding the editor hides both sides.
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.right_tabs = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let right = cx.debug_bounds("right-file-tabs").unwrap();
    assert!(right.contains(&cx.debug_bounds("merge-tab").unwrap().center()));
    assert!(cx.debug_bounds("expand-reader").unwrap().right() <= right.left());
    let split = cx.debug_bounds("merge-right").unwrap();
    for _ in 0..2 {
        click(cx, "expand-reader");
        cx.run_until_parked();
        assert!(cx.debug_bounds("merge-right").unwrap().right() > split.right() + px(120.));
        click(cx, "expand-reader");
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("merge-right").unwrap(), split);
        assert_eq!(offsets(cx), before);
    }
    click(cx, "open-file-list");
    cx.simulate_keystrokes("up enter");
    poll_until(&view, cx, |s| {
        s.page == Page::Code && s.content_loaded && s.content == "// extra 7"
    });
    click(cx, "merge-tab");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).editing_conflict));
    assert_eq!(offsets(cx), before);
    assert_eq!(fs::read_to_string(&file).unwrap(), contents);
}

#[gpui::test]
fn git_index_commit_preserves_unstaged_edits_and_untracked_files(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    let staged = fs::read(&file).unwrap();
    git(&root, &["add", "b.txt"]);
    fs::write(&file, "working only\n").unwrap();
    fs::create_dir(root.join("notes")).unwrap();
    fs::write(root.join("notes/new.txt"), "untracked").unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    assert!(cx.debug_bounds("changed-folder-0").is_some());
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    assert!(cx.debug_bounds("check-file-0").is_some());
    assert!(cx.debug_bounds("change-?-1").is_some());
    assert!(cx.debug_bounds("group-staged").is_some());
    assert!(cx.debug_bounds("group-working").is_some());
    let expanded = cx.debug_bounds("group-staged").unwrap();
    click(cx, "group-working");
    cx.run_until_parked();
    assert!(cx.debug_bounds("group-staged").unwrap().top() < expanded.top());
    click(cx, "group-working");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("group-staged").unwrap(), expanded);
    click(cx, "read-change-2");
    poll_until(&view, cx, |s| s.content_loaded && s.staged);
    cx.update(|_, cx| assert_eq!(view.read(cx).content.as_bytes(), staged));
    click(cx, "read-change-0");
    poll_until(&view, cx, |s| s.content_loaded && !s.staged);
    cx.update(|_, cx| assert_eq!(view.read(cx).content, "working only\n"));
    cx.simulate_keystrokes("cmd-k");
    cx.simulate_input("only reviewed index");
    cx.run_until_parked();
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (2, 0));
    assert_eq!(git(&root, &["show", "HEAD:b.txt"]), staged);
    assert_eq!(fs::read(&file).unwrap(), b"working only\n");
    assert_eq!(
        git(&root, &["status", "--porcelain"]),
        b" M b.txt\n?? notes/\n"
    );
    click(cx, "toggle-file-1");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 1));
    assert_eq!(
        git(&root, &["diff", "--cached", "--name-only"]),
        b"notes/new.txt\n"
    );
    assert!(cx.debug_bounds("change-A-1").is_some());
    click(cx, "toggle-file-1");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (2, 0));
    assert_eq!(
        git(&root, &["status", "--porcelain"]),
        b" M b.txt\n?? notes/\n"
    );
}

#[gpui::test]
fn git_hunk_shortcuts_target_one_block_and_keep_rollback_confirmation(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    let initial = fs::read_to_string(&file).unwrap();
    let change = initial.replace("line 180\n", "tail\n");
    fs::write(&file, &change).unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.review.starts.len() == 2
    });
    cx.simulate_keystrokes("f7");
    click(cx, "rollback-hunk");
    cx.run_until_parked();
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(&file).unwrap(), change);
    click(cx, "stage-hunk");
    poll_until(&view, cx, |s| {
        !s.busy && s.content_loaded && s.change_counts() == (1, 1)
    });
    let index = String::from_utf8(git(&root, &["show", ":b.txt"])).unwrap();
    assert!(index.contains("tail") && !index.starts_with("local"));
    click(cx, "scope-staged");
    poll_until(&view, cx, |s| s.content_loaded && s.staged);
    click(cx, "stage-hunk");
    poll_until(&view, cx, |s| {
        !s.busy && s.content_loaded && s.change_counts() == (1, 0)
    });
    assert!(git(&root, &["diff", "--cached"]).is_empty());
    assert_eq!(fs::read_to_string(&file).unwrap(), change);
}

#[gpui::test]
fn git_index_commit_warns_about_filters_and_rejects_external_staging(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let previous = git(&root, &["rev-parse", "HEAD"]);
    git(&root, &["add", "b.txt"]);
    fs::write(root.join("other.txt"), "still local").unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    click(cx, "group-staged");
    cx.run_until_parked();
    assert!(cx.debug_bounds("hidden-staged-1").is_some());
    click(cx, "group-staged");
    click(cx, "change-filter");
    cx.simulate_input("other");
    cx.run_until_parked();
    assert!(cx.debug_bounds("hidden-staged-1").is_some());
    cx.simulate_keystrokes("cmd-k");
    cx.simulate_input("reviewed files");
    cx.run_until_parked();
    git(&root, &["add", "other.txt"]);
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (0, 2));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(matches!(
            s.feedback,
            Some(super::super::operation_banner::Failure::Git(_))
        ));
        assert_eq!(s.composer.read(cx).value().as_str(), "reviewed files");
    });
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), previous);
    assert_eq!(
        git(&root, &["diff", "--cached", "--name-only"]),
        b"b.txt\nother.txt\n"
    );
    let with_banner = cx.debug_bounds("change-filter").unwrap().top();
    let height = cx.debug_bounds("git-error-banner").unwrap().size.height;
    click(cx, "toggle-file-0");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (1, 1));
    cx.update(|_, cx| assert!(view.read(cx).feedback.is_none()));
    // Assert reclaimed space via the always-present control. GPUI keeps
    // debug bounds of removed elements in its recycled frame map.
    assert!(cx.debug_bounds("change-filter").unwrap().top() <= with_banner - height + px(1.));
    click(cx, "sidebar-commit");
    poll_until(&view, cx, |s| {
        if s.busy {
            return false;
        }
        assert_eq!(s.change_counts(), (1, 0), "Git operations: {:?}", s.log);
        true
    });
    assert_eq!(
        git(&root, &["show", "--pretty=", "--name-only", "HEAD"]),
        b"b.txt\n"
    );
    assert_eq!(git(&root, &["status", "--porcelain"]), b"?? other.txt\n");
}

#[gpui::test]
fn merge_wrap_tracks_conflict_edges_scroll_edit_and_save(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    let body = |name: &str, count: usize| {
        format!(
            "header\n{name} {} END_ONE\n{}shared {}\n{}second {name} {} END_TWO\n{}",
            "segment ".repeat(count),
            "padding\n".repeat(40),
            "wide ".repeat(80),
            "padding\n".repeat(40),
            "word ".repeat(count),
            "tail\n".repeat(44),
        )
    };
    fs::write(&file, body("base", 6)).unwrap();
    git(&root, &["commit", "-qam", "long base"]);
    git(&root, &["switch", "-qc", "incoming"]);
    let theirs = body("incoming", 22);
    fs::write(&file, &theirs).unwrap();
    git(&root, &["commit", "-qam", "incoming"]);
    git(&root, &["switch", "-q", "main"]);
    let ours = body("ours", 36);
    fs::write(&file, &ours).unwrap();
    git(&root, &["commit", "-qam", "ours"]);
    let merge = Command::new("git")
        .current_dir(&root)
        .args(["merge", "--no-commit", "incoming"])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    let unmerged = git(&root, &["ls-files", "-u"]);
    let original = fs::read(&file).unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| !s.busy && s.snapshot.is_some());
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && s.selected_conflict());
    click(cx, "resolve");
    poll_until(&view, cx, |s| s.editing_conflict);
    let initial = cx.update(|_, cx| view.read(cx).editor.read(cx).value().to_string());
    click(cx, "wrap-code");
    cx.run_until_parked();
    let band = |cx: &mut gpui::VisualTestContext, col: usize, token: &str| {
        let rect = cx
            .debug_bounds(["merge-left", "merge-result", "merge-right"][col])
            .unwrap();
        cx.update(|_, cx| {
            let s = view.read(cx);
            let input = [&s.source_left, &s.editor, &s.source_right][col].read(cx);
            let row = input
                .value()
                .lines()
                .position(|l| l.contains(token))
                .unwrap();
            let (first, edges) = input.visible_code_rows().unwrap();
            let i = row.checked_sub(first).expect("row before viewport");
            let y = rect.top() + px(super::super::viewport::READER_INSET);
            (y + edges[i]..y + edges[i + 1], input.code_viewport().1)
        })
    };
    let (left, h) = band(cx, 0, "END_ONE");
    assert!(left.end - left.start > h * 2.);
    let (right, _) = band(cx, 2, "END_ONE");
    assert!(right.end - right.start > h);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.soft_wrap);
        assert_eq!(s.editor.read(cx).value().as_ref(), initial);
        assert_eq!(s.source_left.read(cx).value().as_ref(), ours);
        assert_eq!(s.source_right.read(cx).value().as_ref(), theirs);
        assert_eq!(s.merge.as_ref().unwrap().session.total(), 2);
    });
    click(cx, "merge-ours-0");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("END_ONE");
    cx.run_until_parked();
    assert_eq!(super::super::viewport::PAINTED_MATCHES.get(), (1, 1));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let (middle, _) = band(cx, 1, "END_ONE");
    assert!(middle.end - middle.start > h);
    let append = cx.debug_bounds("merge-theirs-0").unwrap();
    assert!((append.center().y - (right.start + right.end) / 2.).abs() <= px(1.));
    let pane = cx.debug_bounds("merge-result").unwrap();
    cx.simulate_click(
        point(pane.left() + px(72.), middle.end - h / 2.),
        Modifiers::default(),
    );
    cx.simulate_input("λ");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.editor
                .read(cx)
                .value()
                .lines()
                .nth(1)
                .unwrap()
                .contains('λ')
        );
    });
    cx.simulate_keystrokes("cmd-z f7");
    cx.run_until_parked();
    let (next, _) = band(cx, 0, "END_TWO");
    let pane = cx.debug_bounds("merge-left").unwrap();
    assert!(next.start > pane.top() && next.end < pane.bottom());
    let tops = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            [&s.source_left, &s.editor, &s.source_right].map(|input| input.read(cx).code_scroll().y)
        })
    };
    let old = tops(cx);
    let before = cx.debug_bounds("merge-ours-1").unwrap().center().y;
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -h * 2.)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    let after = cx.debug_bounds("merge-ours-1").unwrap().center().y;
    let now = tops(cx);
    assert_eq!(now[0] - old[0], h * 2.);
    assert!(now[1] > old[1] && now[2] > old[2], "{old:?} -> {now:?}");
    // The button lies halfway between the left and result spans. Their
    // scroll distances can differ when the panes wrap into different heights.
    let midpoint_delta = (now[0] - old[0] + now[1] - old[1]) / 2.;
    assert!((before - after - midpoint_delta).abs() <= px(1.));
    let anchored = band(cx, 0, "END_TWO").0.start - pane.top();
    for width in [1040., 1400.] {
        cx.simulate_resize(gpui::size(px(width), px(900.)));
        cx.run_until_parked();
        let current = band(cx, 0, "END_TWO").0.start - cx.debug_bounds("merge-left").unwrap().top();
        assert!(
            (current - anchored).abs() <= px(1.),
            "{current:?} vs {anchored:?}"
        );
    }
    cx.simulate_keystrokes("alt-z");
    cx.run_until_parked();
    let (single, _) = band(cx, 0, "END_TWO");
    assert_eq!(single.end - single.start, h);
    click(cx, "wrap-code");
    cx.run_until_parked();
    click(cx, "merge-theirs-1");
    cx.run_until_parked();
    let expected = ours.replace(
        ours.lines().find(|line| line.contains("END_TWO")).unwrap(),
        theirs
            .lines()
            .find(|line| line.contains("END_TWO"))
            .unwrap(),
    );
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.merge.as_ref().unwrap().session.remaining(), 0);
        assert_eq!(s.editor.read(cx).value().as_ref(), expected);
    });
    assert_eq!(fs::read(&file).unwrap(), original);
    click(cx, "save-only");
    poll_until(&view, cx, |s| {
        !s.editing_conflict && !s.busy && s.content_loaded
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
}
