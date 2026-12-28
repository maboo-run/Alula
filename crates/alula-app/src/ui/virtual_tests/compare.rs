use super::*;
use std::{fs, path::Path, process::Command};

pub(super) fn git(root: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    output.stdout
}

pub(super) fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "Review"]);
    git(root, &["config", "user.email", "review@example.invalid"]);
    git(root, &["config", "core.hooksPath", ".git/hooks"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    let old: String = (1..=200).map(|i| format!("line {i}\n")).collect();
    fs::write(root.join("a.txt"), "gone\n").unwrap();
    fs::write(root.join("b.txt"), &old).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    git(root, &["branch", "base"]);
    let new = old
        .replace("line 2\n", "added\nfirst\n")
        .replace("line 90\n", &format!("second {}\n", "x".repeat(220)));
    fs::remove_file(root.join("a.txt")).unwrap();
    fs::write(root.join("b.txt"), &new).unwrap();
    git(root, &["commit", "-qam", "two edits"]);
    fs::write(root.join("b.txt"), format!("local\n{new}")).unwrap();
    dir
}

fn open_comparison<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (gpui::Entity<Workspace>, &'a mut gpui::VisualTestContext) {
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.to_owned(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    click(cx, "direct-compare");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.content_loaded);
    (view, cx)
}

#[gpui::test]
fn history_badges_and_containing_branches(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["branch", "-d", "base"]);
    git(
        &root,
        &[
            "update-ref",
            "refs/remotes/origin/feature-long-name-for-history",
            "HEAD",
        ],
    );
    git(&root, &["tag", "v1"]);
    let status = git(&root, &["status", "--porcelain"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 2);
    let badge = cx.debug_bounds("history-badge-0").unwrap();
    let author = cx.debug_bounds("history-author-0").unwrap();
    let plain = cx.debug_bounds("history-author-1").unwrap();
    assert_eq!(author.left(), plain.left());
    assert_eq!(author.size.width, plain.size.width);
    assert!(author.size.width >= px(50.), "{author:?}");
    assert!(badge.bottom() <= author.top());
    assert!(cx.debug_bounds("history-title-0").unwrap().right() <= badge.left());
    assert!(author.right() <= cx.debug_bounds("history-date-0").unwrap().left());
    assert!(cx.debug_bounds("history-badge-1").is_none());
    cx.simulate_mouse_move(badge.center(), None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(850));
    cx.run_until_parked();
    assert!(cx.debug_bounds("history-tip-0").is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.timeline.scope.as_ref().unwrap().labels(&s.history[0].id),
            ["main", "origin/feature-long-name-for-history", "标签 v1"]
        );
    });
    let open = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let p = cx.debug_bounds(id).unwrap().center();
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("containing-card").is_some());
        cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Containing));
    };
    open(cx, "history-1");
    poll_until(&view, cx, |s| {
        s.timeline
            .containing
            .as_ref()
            .is_some_and(|r| r.branches().len() == 2)
    });
    cx.simulate_input("ORIGIN");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        let lookup = s.timeline.containing.as_ref().unwrap();
        assert_eq!(lookup.id, s.history[1].id);
        assert_eq!(lookup.matches(cx), [1]);
    });
    assert!(cx.debug_bounds("containing-row-0").is_some());
    cx.simulate_input("not-found");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.timeline
                .containing
                .as_ref()
                .unwrap()
                .matches(cx)
                .is_empty()
        );
    });
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        assert!(view.read(cx).overlay == Overlay::None && view.read(cx).page == Page::Changes)
    });
    open(cx, "history-0");
    cx.simulate_click(point(px(10.), px(210.)), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    open(cx, "history-1");
    poll_until(&view, cx, |s| {
        s.timeline
            .containing
            .as_ref()
            .is_some_and(|r| r.branches().len() == 2)
    });
    cx.simulate_keystrokes("down up down enter");
    poll_until(&view, cx, |s| {
        s.page == Page::History && s.content_loaded && !s.history_loading
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.timeline.branch.as_deref(),
            Some("refs/remotes/origin/feature-long-name-for-history")
        );
        assert!(s.timeline.containing.is_none());
    });
    open(cx, "commit-details");
    poll_until(&view, cx, |s| {
        s.timeline
            .containing
            .as_ref()
            .is_some_and(|r| r.branches().len() == 2)
    });
    click(cx, "containing-row-0");
    poll_until(&view, cx, |s| {
        s.timeline.branch.as_deref() == Some("refs/heads/main") && s.content_loaded
    });
    // Reopen after the refs move. The older commit is in these branches,
    // even though the pinned history has no direct labels on its row.
    for i in 0..12 {
        git(&root, &["branch", &format!("topic/{i:02}"), "HEAD^"]);
    }
    open(cx, "history-1");
    poll_until(&view, cx, |s| {
        s.timeline
            .containing
            .as_ref()
            .is_some_and(|r| r.branches().len() == 14)
    });
    let p = cx.debug_bounds("containing-row-1").unwrap().center();
    for dy in [-800., 800.] {
        cx.simulate_event(ScrollWheelEvent {
            position: p,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        let bounds = cx
            .debug_bounds(if dy < 0. {
                "containing-row-13"
            } else {
                "containing-row-0"
            })
            .unwrap();
        let card = cx.debug_bounds("containing-card").unwrap();
        assert!(bounds.top() > card.top() && bounds.bottom() < card.bottom());
    }
    click(cx, "close-containing");
    open(cx, "history-0");
    poll_until(&view, cx, |s| {
        s.timeline
            .containing
            .as_ref()
            .is_some_and(|r| r.branches().len() == 2)
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
}

#[gpui::test]
fn empty_bookmarks_reach_the_editor_divider(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["commit", "-qam", "clean"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = false;
            s.open(root, cx);
        })
    });
    poll_until(&view, cx, |s| {
        s.snapshot.as_ref().is_some_and(|r| r.changes.is_empty()) && !s.busy
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let frame = |cx: &mut gpui::VisualTestContext, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let edge = cx.debug_bounds("file-tabs").unwrap().left();
        let rail = cx.debug_bounds("sidebar-track").unwrap();
        let git = cx.debug_bounds("git").unwrap();
        assert!((rail.right() - (edge - px(16.))).abs() <= px(1.));
        assert!((git.right() - (edge - px(18.))).abs() <= px(1.));
        assert!(git.size.width >= px(64.));
        rail
    };
    for width in [1440., 1000., 1620., 1260.] {
        cx.simulate_resize(size(px(width), px(868.)));
        let rail = frame(cx, 200);
        cx.simulate_click(rail.center(), Modifiers::default());
        cx.update(|_, cx| assert!(view.read(cx).reading.bookmarks));
        for ms in [0, 80, 120] {
            assert_eq!(frame(cx, ms), rail);
        }
        cx.simulate_click(
            point(rail.left() + px(6.), rail.center().y),
            Modifiers::default(),
        );
        cx.update(|_, cx| assert!(!view.read(cx).reading.bookmarks));
        assert_eq!(frame(cx, 200), rail);
    }

    // Hit the actual divider and the far end of Git rather than relying on
    // the tab selectors to tell us where to click.
    click(cx, "bookmarks");
    let before = frame(cx, 200);
    let editor = cx.debug_bounds("file-tabs").unwrap();
    let handle = point(editor.left() - px(3.), editor.center().y);
    let button = gpui::MouseButton::Left;
    cx.simulate_mouse_move(handle, None, Modifiers::default());
    cx.simulate_mouse_down(handle, button, Modifiers::default());
    for delta in [10., 80., 130.] {
        cx.simulate_mouse_move(
            handle + point(px(delta), px(0.)),
            Some(button),
            Modifiers::default(),
        );
        cx.run_until_parked();
    }
    cx.simulate_mouse_up(
        handle + point(px(130.), px(0.)),
        button,
        Modifiers::default(),
    );
    let after = frame(cx, 200);
    assert!(
        after.size.width > before.size.width + px(60.),
        "{before:?} {after:?}"
    );
    let edge = cx.debug_bounds("file-tabs").unwrap().left();
    cx.simulate_click(
        point(edge - px(22.), after.center().y),
        Modifiers::default(),
    );
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    click(cx, "bookmarks");
    poll_until(&view, cx, |s| {
        s.page == Page::Code && s.reading.bookmarks && s.content_loaded
    });
    assert_eq!(frame(cx, 200), after);
}

#[gpui::test]
fn workspace_round_trip(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path();
    let before = git(root, &["status", "--porcelain"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let (view, cx) = open_comparison(cx, root);
    click(cx, "compare-worktree");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Compare));
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    let cell = "cell-1-91";
    for (delta, phase) in [
        (point(px(-12.), px(-123.)), TouchPhase::Started),
        (point(px(-90.), px(0.)), TouchPhase::Moved),
        (point(px(-71.), px(-18.)), TouchPhase::Started),
        (point(px(0.), px(60.)), TouchPhase::Moved),
    ] {
        let position = cx.debug_bounds(cell).unwrap().center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(delta),
            touch_phase: phase,
            ..Default::default()
        });
        cx.run_until_parked();
    }
    let top = cx.debug_bounds(cell).unwrap().top();
    let verify = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.page == Page::Compare);
            assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
            assert_eq!(s.change_index, 1);
            assert_eq!(s.display.offset.get(), 71.);
            assert!(!s.content.starts_with("local"));
            assert_eq!(s.display.target, s.active_compare);
        });
        assert_eq!(cx.debug_bounds(cell).unwrap().top(), top);
    };
    verify(cx);
    let saved_rows = cx.update(|_, cx| view.read(cx).rows.clone());
    click(cx, "compare-worktree");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.content_loaded && s.page == Page::Compare && !s.content.is_empty());
    });
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert!(s.content.starts_with("local"));
        assert_eq!(s.reader.read(cx).cursor_position().line, 91);
    });
    let pane = cx.update(|_, cx| {
        let s = view.read(cx);
        let pane = s.reading.bounds[0].get();
        assert!(
            (s.viewport.row_y(false, 91) - f32::from(pane.size.height) / 3.).abs()
                < s.viewport.row_height()
        );
        pane
    });
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-48.5))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    let y = cx.update(|_, cx| view.read(cx).viewport.row_y(false, 90));
    click(cx, "direct-compare");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.page == Page::Compare);
    });
    poll_until(&view, cx, |s| s.content_loaded);
    verify(cx);
    cx.update(|_, cx| assert!(Arc::ptr_eq(&saved_rows, &view.read(cx).rows)));
    let p = cx.debug_bounds("cell-0-89").unwrap().center();
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down down down enter");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 90));
    cx.update(|_, cx| assert!((view.read(cx).viewport.row_y(false, 90) - y).abs() < 0.5));
    click(cx, "git");
    cx.update(|_, cx| assert!(view.read(cx).content_loaded));
    poll_until(&view, cx, |s| s.content_loaded);
    verify(cx);
    cx.update(|_, cx| assert!(Arc::ptr_eq(&saved_rows, &view.read(cx).rows)));
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(root, &["status", "--porcelain"]), before);
}

#[gpui::test]
fn keyboard_return_and_moving_head(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path();
    let (view, cx) = open_comparison(cx, root);
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    click(cx, "diff-layout");
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    let y = cx.debug_bounds("cell-1-91").unwrap().top();
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.simulate_keystrokes("alt-cmd-left");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Compare));
    poll_until(&view, cx, |s| s.content_loaded);
    assert_eq!(cx.debug_bounds("cell-1-91").unwrap().top(), y);
    cx.simulate_keystrokes("escape");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    click(cx, "close-tab-0");
    cx.update(|_, cx| assert!(view.read(cx).selected.is_none()));
    click(cx, "direct-compare");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.page == Page::Compare);
    });
    poll_until(&view, cx, |s| s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.change_index, 1);
        assert!(s.unified);
    });
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    fs::write(root.join("b.txt"), "other version\n").unwrap();
    git(root, &["commit", "-qam", "new version"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    click(cx, "direct-compare");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.page == Page::Compare);
    });
    poll_until(&view, cx, |s| s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("a.txt")));
        assert_eq!(s.change_index, 0);
        assert_eq!(
            s.comparison.summary.as_ref().unwrap().new,
            String::from_utf8(head).unwrap().trim()
        );
    });
    assert!(git(root, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn scroll_without_selecting_and_restore_both_lists(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path();
    for i in 0..62 {
        fs::write(root.join(format!("z{i}.txt")), "added\n").unwrap();
    }
    git(root, &["add", "--", "z*.txt"]);
    git(root, &["commit", "-qm", "long list"]);
    let (view, cx) = open_comparison(cx, root);
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    let row_height = cx.debug_bounds("diff-1").unwrap().size.height;
    for (id, dy) in [
        ("file-1", px(-410.)),
        ("diff-1", -row_height * 52. - px(4.)),
    ] {
        let position = cx.debug_bounds(id).unwrap().center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), dy)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    }
    let offsets = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.change_index, 0);
            let y = s.diff_scroll.0.borrow().base_handle.offset().y;
            let tree = s.review_scroll.0.borrow().base_handle.offset().y;
            assert!(y < -row_height * 45. && tree < px(-300.));
            (y, tree)
        })
    };
    let before = offsets(cx);
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let row = view.read(cx).reader.read(cx).cursor_position().line;
        assert_eq!(row, (-before.0 / row_height) as u32 + 1);
    });
    click(cx, "direct-compare");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.page == Page::Compare);
    });
    poll_until(&view, cx, |s| s.content_loaded);
    assert_eq!(offsets(cx), before);
}

#[gpui::test]
fn resume_saved_base_and_change_it_from_compare(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["branch", "parallel"]);
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.restore_reading = true;
            s.settings.workspace = vec![alula_platform::SavedProject {
                root: root.clone(),
                compare_base: "refs/heads/base".into(),
                ..Default::default()
            }];
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "direct-compare");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Compare));
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "compare-base");
    cx.simulate_input("parallel");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.comparison.base == "refs/heads/parallel" && s.comparison.summary.is_some()
    });
    cx.update(|_, cx| assert!(view.read(cx).compared_files.is_empty()));
    cx.simulate_keystrokes("escape");
    click(cx, "direct-compare");
    poll_until(&view, cx, |s| {
        s.page == Page::Compare && s.comparison.summary.is_some()
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.compared_files.is_empty());
        assert_eq!(s.comparison.base, "refs/heads/parallel");
    });
    click(cx, "compare-base");
    cx.simulate_input("base");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("escape");
    git(&root, &["update-ref", "refs/heads/base", "HEAD"]);
    click(cx, "direct-compare");
    poll_until(&view, cx, |s| {
        s.page == Page::Compare && s.comparison.summary.is_some()
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        let summary = s.comparison.summary.as_ref().unwrap();
        assert_eq!(summary.old, summary.new);
        assert!(s.compared_files.is_empty() && s.selected.is_none());
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn comparison_ignores_legacy_merge_base_setting(cx: &mut TestAppContext) {
    use alula_platform::SavedProject;
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let base = git(&root, &["rev-parse", "base"]);
    let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    let diverged = git(
        &root,
        &[
            "commit-tree",
            std::str::from_utf8(&tree).unwrap().trim(),
            "-p",
            std::str::from_utf8(&base).unwrap().trim(),
            "-m",
            "parallel",
        ],
    );
    let oid = std::str::from_utf8(&diverged).unwrap().trim();
    git(&root, &["update-ref", "refs/heads/base", oid]);
    let saved: SavedProject = serde_json::from_value(serde_json::json!({
        "root":root,"view":"compare","compare_base":"refs/heads/base","branch_only":true
    }))
    .unwrap();
    assert!(
        serde_json::to_value(&saved)
            .unwrap()
            .get("branch_only")
            .is_none()
    );
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.restore_reading = true;
            s.settings.workspace = vec![saved];
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, cx, |s| {
        s.page == Page::Compare && s.comparison.summary.is_some() && !s.comparison.loading
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.comparison.summary.as_ref().unwrap().old, oid);
        assert!(s.compared_files.is_empty());
    });
    assert!(cx.debug_bounds("compare-worktree").is_none());
}

#[gpui::test]
fn source_menu_selection_review(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let pane = cx.debug_bounds("sidebar-pane").unwrap();
    let p = cx.update(|_, cx| {
        let s = view.read(cx);
        s.reading.bounds[0].get().origin + point(px(9.), px(s.viewport.row_y(false, 2) + 5.))
    });
    let menu = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
        let bounds = cx.debug_bounds("line-menu").unwrap();
        assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(900.));
    };
    cx.simulate_click(p, Modifiers::default());
    cx.simulate_keystrokes("home shift-down shift-end");
    menu(cx);
    assert!(cx.debug_bounds("menu-compare-lines").is_none());
    assert!(cx.debug_bounds("menu-compare-file").is_none());
    click(cx, "menu-history-lines");
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code && s.history_anchor.is_none());
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        let rows = s.tools.review.as_ref().unwrap().compared().unwrap();
        assert_eq!(rows[0].kind, alula_code::DiffKind::Equal);
        assert_eq!(rows[0].old.as_ref().unwrap().text, "line 1");
        assert_eq!(rows[1].old.as_ref().unwrap().text, "line 2");
        assert_eq!(rows[1].new.as_ref().unwrap().number, 2);
        assert_eq!(rows[2].new.as_ref().unwrap().text, "first");
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[5].old.as_ref().unwrap().number, 5);
        assert_eq!(rows[5].new.as_ref().unwrap().number, 6);
    });
    assert!(
        cx.debug_bounds("line-commit-1").unwrap().right()
            <= cx.debug_bounds("source-diff-0").unwrap().left()
    );
    click(cx, "cell-0-2");
    cx.simulate_keystrokes("cmd-c");
    cx.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "line 2"));
    let card = cx.debug_bounds("source-comparison").unwrap();
    assert_eq!(card.size.height, px(520.));
    assert!(cx.debug_bounds("history-column-0").is_none());
    assert!(cx.debug_bounds("history-column-1").is_none());
    assert_eq!(
        cx.debug_bounds("cell-0-1").unwrap().right(),
        cx.debug_bounds("cell-1-1").unwrap().left()
    );
    assert!(cx.debug_bounds("source-diff-5").unwrap().bottom() < card.bottom() - px(80.));
    cx.simulate_keystrokes("down");
    let initial = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let rows = view
                .read(cx)
                .tools
                .review
                .as_ref()
                .unwrap()
                .compared()
                .unwrap();
            let added = rows
                .iter()
                .find(|r| r.kind == alula_code::DiffKind::Added)
                .unwrap();
            assert!(added.old.is_none());
            assert_eq!(added.new.as_ref().unwrap().number, 2);
            assert_eq!(added.new.as_ref().unwrap().text, "line 2");
        })
    };
    initial(cx);
    assert_eq!(cx.debug_bounds("source-comparison").unwrap(), card);
    cx.simulate_resize(size(px(1100.), px(480.)));
    cx.run_until_parked();
    let small = cx.debug_bounds("source-comparison").unwrap();
    assert!(
        small.top() > px(0.) && small.bottom() < px(480.) && small.size.height < card.size.height
    );
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("source-comparison").unwrap(), card);
    cx.simulate_keystrokes("up");
    click(cx, "line-commit-1");
    initial(cx);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).tools.review.is_none()));
    menu(cx);
    click(cx, "menu-history-file");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    // File history and its sidebar return should fill the same space as Code.
    assert_eq!(cx.debug_bounds("sidebar-pane").unwrap(), pane);
    assert!(cx.debug_bounds("return-main").is_none());
    click(cx, "code");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    click(cx, "git");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::History && s.content_loaded);
        assert_eq!(s.timeline.source_filter(), Some(("b.txt", None)));
    });
    assert_eq!(cx.debug_bounds("sidebar-pane").unwrap(), pane);
    cx.simulate_keystrokes("escape");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn source_menu_draft_and_new_lines(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let contents = fs::read(root.join("b.txt")).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("draft ");
    cx.run_until_parked();
    let menu = |cx: &mut gpui::VisualTestContext| {
        let p = cx
            .update(|_, cx| view.read(cx).reading.bounds[0].get().origin + point(px(10.), px(16.)));
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    };
    cx.simulate_keystrokes("cmd-a");
    menu(cx);
    click(cx, "menu-history-lines");
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    cx.update(|_, cx| {
        let r = view.read(cx).tools.review.as_ref().unwrap();
        assert!(r.compared().unwrap().len() >= 200);
        assert_eq!(
            r.compared().unwrap()[0].new.as_ref().unwrap().text,
            "line 1"
        );
    });
    let pane = cx.debug_bounds("source-comparison").unwrap();
    assert_eq!(pane.size.height, px(520.));
    let first = cx.debug_bounds("source-diff-0").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: first.center(),
        delta: ScrollDelta::Pixels(point(px(-55.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).tools.review.as_ref().unwrap().offsets().0,
            55.
        )
    });
    for delta in [-900., 900.] {
        cx.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let (_, y) = view.read(cx).tools.review.as_ref().unwrap().offsets();
            if delta < 0. {
                assert!(y < -100.);
            } else {
                assert_eq!(y, 0.);
            }
        });
    }
    cx.simulate_click(point(px(28.), px(490.)), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).tools.review.is_none()));
    cx.simulate_keystrokes("left");
    menu(cx);
    click(cx, "menu-history-lines");
    poll_until(&view, cx, |s| {
        s.tools
            .review
            .as_ref()
            .is_some_and(|r| r.message.contains("尚无提交历史"))
    });
    cx.simulate_keystrokes("escape");
    menu(cx);
    click(cx, "menu-history-lines");
    cx.simulate_keystrokes("escape");
    menu(cx);
    click(cx, "menu-history-file");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.simulate_keystrokes("escape");
    poll_until(&view, cx, |s| {
        s.page == Page::Code && s.content_loaded && s.tools.modified
    });
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .starts_with("draft local")
        )
    });
    let editor = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    cx.simulate_click(editor.center(), Modifiers::default());
    cx.simulate_keystrokes("cmd-a");
    cx.update(|_, cx| assert!(!view.read(cx).reader.read(cx).code_selection().is_empty()));
    menu(cx);
    click(cx, "menu-history-lines");
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    let at = cx.debug_bounds("line-commit-0").unwrap().center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    assert!(cx.debug_bounds("menu-line-commit").is_some());
    cx.simulate_keystrokes("down enter");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::History));
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        let anchor = s.history_anchor.as_ref().unwrap();
        assert_eq!(anchor.summary, "two edits");
        assert_eq!(anchor.original_line, 2);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
    });
    cx.simulate_keystrokes("escape");
    poll_until(&view, cx, |s| {
        s.page == Page::Code && s.content_loaded && s.tools.modified
    });
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .starts_with("draft local")
        )
    });
    assert_eq!(fs::read(root.join("b.txt")).unwrap(), contents);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn direct_branch_review_from_code(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    let search = cx.debug_bounds("start-search").unwrap();
    let changes = cx.debug_bounds("start-git").unwrap();
    assert!(search.right() <= changes.left());
    // GPUI retains selectors from the welcome screen. Verify the current card
    // ends at the actions row with only its bottom padding left.
    assert_eq!(search.top(), changes.top());
    assert!(cx.debug_bounds("start-card").unwrap().bottom() - changes.bottom() <= px(20.));
    click(cx, "start-search");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Search));
    cx.simulate_keystrokes("escape");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("draft ");
    cx.run_until_parked();
    click(cx, "direct-compare");
    cx.simulate_input("base");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Code));
    click(cx, "direct-compare");
    cx.simulate_input("base");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.comparison.base, "refs/heads/base");
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
    });
    click(cx, "return-main");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    click(cx, "direct-compare");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    click(cx, "compare-base");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Compare));
    cx.simulate_keystrokes("escape");
    let position = cx.debug_bounds("cell-1-3").unwrap().center();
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
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 3));
    click(cx, "direct-compare");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.page == Page::Compare);
    });
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    cx.simulate_keystrokes("escape");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified);
        assert!(s.reader.read(cx).value().starts_with("draft local"));
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn line_history_empty_merge(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    // Both parents changed the selection. Git -L includes the merge without a patch.
    git(&root, &["commit", "-qam", "prefix"]);
    git(&root, &["switch", "-qc", "other", "base"]);
    let path = root.join("b.txt");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("line 10\n", "other\n")).unwrap();
    git(&root, &["commit", "-qam", "edit"]);
    git(&root, &["switch", "-q", "main"]);
    git(&root, &["merge", "-qm", "merge", "other"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let pos =
        cx.update(|_, cx| view.read(cx).reading.bounds[0].get().origin + point(px(9.), px(12.)));
    let open = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(pos, Modifiers::default());
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
        click(cx, "menu-history-lines");
        poll_until(&view, cx, |s| {
            s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
        });
        cx.update(|_, cx| {
            let r = view.read(cx).tools.review.as_ref().unwrap();
            assert_eq!(r.selected_commit().subject, "merge");
            assert!(r.compared().unwrap().is_empty());
        });
    };
    open(cx);
    let card = cx.debug_bounds("source-comparison").unwrap();
    let message = cx.debug_bounds("history-no-diff").unwrap();
    let pane = cx.debug_bounds("history-preview").unwrap();
    assert_eq!(card.size.height, px(520.));
    assert!(pane.left() > cx.debug_bounds("line-commit-0").unwrap().right());
    assert!((message.center().x - pane.center().x).abs() <= px(1.));
    assert!((message.center().y - pane.center().y).abs() <= px(1.));
    assert!(cx.debug_bounds("history-column-0").is_none());
    assert!(cx.debug_bounds("history-column-1").is_none());
    cx.simulate_click(pane.origin + point(px(20.), px(10.)), Modifiers::default());
    cx.simulate_keystrokes("down");
    assert!(cx.debug_bounds("source-diff-0").is_some());
    click(cx, "line-commit-0");
    assert_eq!(cx.debug_bounds("source-comparison").unwrap(), card);
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .tools
                .review
                .as_ref()
                .unwrap()
                .compared()
                .unwrap()
                .is_empty()
        )
    });
    cx.simulate_keystrokes("escape");
    open(cx);
    assert_eq!(cx.debug_bounds("history-no-diff").unwrap(), message);
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn line_history_scroll_and_reopen(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    let text = fs::read_to_string(&path).unwrap();
    let head = text.strip_prefix("local\n").unwrap();
    for i in 0..12 {
        fs::write(&path, head.replace("first", &format!("change {i}"))).unwrap();
        git(&root, &["commit", "-qam", &format!("edit {i}")]);
    }
    let first_id = String::from_utf8(git(&root, &["rev-parse", "base"])).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1000.), px(520.)));
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    toggle_source_blame(cx);
    poll_until(&view, cx, |s| s.annotations.is_some());
    let gutter = cx.debug_bounds("source-gutter").unwrap();
    let y = cx.update(|_, cx| view.read(cx).viewport.row_y(false, 2));
    let at = point(gutter.right() - px(16.), gutter.top() + px(y + 5.));
    let open = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_click(at, Modifiers::default());
        poll_until(&view, cx, |s| {
            s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            let r = s.tools.review.as_ref().unwrap();
            assert_eq!(r.message, "14 次提交");
            assert_eq!(
                r.compared().unwrap()[2].new.as_ref().unwrap().text,
                "change 11"
            );
        })
    };
    open(cx);
    let first = cx.debug_bounds("line-commit-0").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: first.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-850.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    click(cx, "line-commit-13");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx)
                .tools
                .review
                .as_ref()
                .unwrap()
                .compared()
                .unwrap()
                .iter()
                .find(|r| r.kind == alula_code::DiffKind::Added)
                .unwrap()
                .new
                .as_ref()
                .unwrap()
                .text,
            "line 2"
        )
    });
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("line-commit-0").unwrap(), first);
    cx.simulate_click(point(px(25.), px(222.)), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).tools.review.is_none()));
    open(cx);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Code));
    open(cx);
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    click(cx, "line-commit-13");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code && s.overlay == Overlay::SourceReview);
        assert!(s.history.is_empty());
    });
    super::git_return::click_twice(cx, "line-commit-13");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::History));
    poll_until(&view, cx, |s| s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected_commit.as_deref(), Some(first_id.trim()));
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert_eq!(s.history_anchor.as_ref().unwrap().original_line, 2);
        assert_eq!(s.motion.diff_row, Some(1));
        assert!(s.content.starts_with("line 1\nline 2\n"));
    });
    assert!(cx.debug_bounds("history-title-0").is_some());
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn branch_history_and_linked_project(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let other = tempfile::tempdir().unwrap();
    let linked = other.path().canonicalize().unwrap().join("linked 工作树");
    git(
        &root,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "base"],
    );
    git(&root, &["branch", "available"]);
    let before = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    let pane = cx.debug_bounds("sidebar-pane").unwrap();
    let choose = |cx: &mut gpui::VisualTestContext, name: &str| {
        click(cx, "branch-picker");
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(name);
        cx.run_until_parked();
    };
    choose(cx, "available");
    cx.simulate_keystrokes("enter");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while !has_dialog(cx) {
        cx.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
        cx.run_until_parked();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(6));
    }
    answer_dialog(cx, "取消");
    cx.simulate_keystrokes("escape");
    choose(cx, "base");
    click(cx, "ref-history-1");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.timeline.branch.as_deref(), Some("refs/heads/base"));
        assert_eq!(s.history.len(), 1);
        assert_eq!(s.history[0].subject, "base");
    });
    assert_eq!(cx.debug_bounds("sidebar-pane").unwrap(), pane);
    assert!(cx.debug_bounds("return-main").is_none());
    cx.simulate_keystrokes("escape");
    choose(cx, "main");
    cx.simulate_keystrokes("alt-enter");
    poll_until(&view, cx, |s| {
        s.page == Page::History && s.content_loaded && s.history.len() == 2
    });
    cx.simulate_keystrokes("escape");
    choose(cx, "base");
    cx.simulate_keystrokes("enter escape");
    choose(cx, "base");
    click(cx, "branch-entry-1");
    poll_until(&view, cx, |s| {
        s.root.as_ref() == Some(&linked) && s.snapshot.is_some() && !s.busy
    });
    choose(cx, "main");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.root.as_ref() == Some(&root) && s.snapshot.is_some() && !s.busy
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).projects.len(), 2));
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
    assert_eq!(git(&root, &["branch", "--show-current"]), b"main\n");
    assert_eq!(git(&linked, &["branch", "--show-current"]), b"base\n");
}

#[gpui::test]
fn git_toolbar_comparison_swaps_revision_direction_and_keeps_the_file(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let before = git(&root, &["status", "--porcelain"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    click(cx, "direct-compare");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    let original = cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.status, "已删除 · −1 行");
        assert_eq!(s.old_text, "gone\n");
        s.comparison.summary.clone().unwrap()
    });
    click(cx, "swap-compare");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "gone\n");
    cx.update(|_, cx| {
        let s = view.read(cx);
        let swapped = s.comparison.summary.as_ref().unwrap();
        assert_eq!((&swapped.old, &swapped.new), (&original.new, &original.old));
        assert_eq!(
            (swapped.ahead, swapped.behind),
            (original.behind, original.ahead)
        );
        assert!(s.old_text.is_empty());
    });
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.old_text.contains("second")
    });
    cx.simulate_keystrokes("f7");
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert_eq!(s.reader.read(cx).cursor_position().line, 91);
    });
    click(cx, "direct-compare");
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.comparison.reversed && s.old_text.contains("second"));
        assert_eq!(s.change_index, 1);
    });
    click(cx, "swap-compare");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
        assert_eq!(s.comparison.summary.as_ref(), Some(&original));
    });
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
}

#[gpui::test]
fn git_history_drawer_resizes_and_restores_with_readable_titles(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    for message in ["third", "fourth", "fifth"] {
        git(&root, &["commit", "--allow-empty", "-qm", message]);
    }
    git(
        &root,
        &[
            "branch",
            "feature/extremely-long-ref-demonstration",
            "HEAD~1",
        ],
    );
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.settings.history_height = 115.;
            s.open(root, cx)
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 5);
    let pane = cx.debug_bounds("sidebar-pane").unwrap();
    assert!(cx.debug_bounds("history-3").unwrap().bottom() <= pane.bottom());
    let badge = cx.debug_bounds("history-badge-1").unwrap();
    let title = cx.debug_bounds("history-title-1").unwrap();
    assert!(title.size.width > badge.size.width * 2.);
    let initial = cx.debug_bounds("drawer").unwrap().center();
    let moved = initial - point(px(0.), px(90.));
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(initial, left, Modifiers::default());
    cx.simulate_mouse_move(moved, Some(left), Modifiers::default());
    cx.simulate_mouse_up(moved, left, Modifiers::default());
    cx.run_until_parked();
    let expanded = cx.debug_bounds("drawer").unwrap();
    assert!((expanded.center().y - moved.y).abs() < px(2.));
    click(cx, "drawer");
    cx.run_until_parked();
    assert!(cx.debug_bounds("drawer").unwrap().top() > initial.y);
    click(cx, "drawer");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("drawer").unwrap(), expanded);
}

#[gpui::test]
fn line_history_uses_each_snapshot_across_renames_and_uncommitted_edits(cx: &mut TestAppContext) {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let path = "归档 文件.txt";
    let current = "当前 文件.txt";
    git(&root, &["mv", "b.txt", path]);
    let prior = fs::read_to_string(root.join(path))
        .unwrap()
        .replace("local\n", "");
    let version = prior
        .replace("line 8\n", "changed eight\n")
        .replace("line 14\n", "inserted\nline 14\n");
    fs::write(root.join(path), &version).unwrap();
    git(&root, &["commit", "-qam", "rename and edit"]);
    let renamed_id = String::from_utf8(git(&root, &["rev-parse", "HEAD"])).unwrap();
    let first_id = String::from_utf8(git(&root, &["rev-parse", "base"])).unwrap();
    git(&root, &["mv", path, current]);
    git(&root, &["commit", "-qm", "move again"]);
    fs::write(
        root.join(current),
        version.replace("line 7\n", "dirty neighbor\n"),
    )
    .unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let open = |cx: &mut gpui::VisualTestContext, row: usize| {
        let p = cx.update(|_, cx| {
            let s = view.read(cx);
            s.reading.bounds[0].get().origin + point(px(85.), px(s.viewport.row_y(false, row) + 5.))
        });
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
        click(cx, "menu-history-lines");
        poll_until(&view, cx, |s| {
            s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
        });
    };
    open(cx, 8);
    cx.update(|_, cx| {
        let review = view.read(cx).tools.review.as_ref().unwrap();
        assert_eq!(review.selected_commit().subject, "rename and edit");
        let rows = review.compared().unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[3].old.as_ref().unwrap().text, "line 8");
        assert_eq!(rows[3].new.as_ref().unwrap().text, "changed eight");
        for side in [&rows[2].old, &rows[2].new] {
            assert_eq!(side.as_ref().unwrap().text, "line 7");
        }
    });
    cx.simulate_keystrokes("down");
    poll_until(&view, cx, |s| {
        s.tools
            .review
            .as_ref()
            .and_then(|r| r.compared())
            .is_some_and(|rows| rows.len() == 7 && rows[3].old.is_none())
    });
    cx.simulate_keystrokes("up");
    cx.update(|_, cx| {
        let rows = view
            .read(cx)
            .tools
            .review
            .as_ref()
            .unwrap()
            .compared()
            .unwrap();
        assert_eq!(rows[3].new.as_ref().unwrap().text, "changed eight");
    });
    cx.simulate_keystrokes("escape");
    open(cx, 14);
    cx.update(|_, cx| {
        let rows = view
            .read(cx)
            .tools
            .review
            .as_ref()
            .unwrap()
            .compared()
            .unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[2].old.as_ref().unwrap().text, "line 13");
        assert!(rows[3].old.is_none());
        assert_eq!(rows[3].new.as_ref().unwrap().text, "inserted");
        assert_eq!(rows[4].old.as_ref().unwrap().text, "line 14");
        assert_eq!(rows[4].new.as_ref().unwrap().text, "line 14");
    });
    cx.simulate_keystrokes("escape");
    open(cx, 8);
    // The context action belongs to the row under the pointer, even if
    // another commit is being previewed.
    let right_click = |cx: &mut gpui::VisualTestContext| {
        let p = cx.debug_bounds("line-commit-1").unwrap().center();
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        let menu = cx.debug_bounds("line-menu").unwrap();
        let item = cx.debug_bounds("menu-line-commit").expect("jump to commit");
        assert!(menu.contains(&item.center()) && menu.bottom() <= px(900.));
    };
    right_click(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.menu.is_none() && s.overlay == Overlay::SourceReview);
        assert_eq!(
            s.tools.review.as_ref().unwrap().selected_commit().id,
            renamed_id.trim()
        );
    });
    right_click(cx);
    click(cx, "menu-line-commit");
    let check = |cx: &mut gpui::VisualTestContext, id: &str, file: &str, line: usize| {
        poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.tools.review.is_none() && s.tools.menu.is_none());
            assert_eq!(s.selected_commit.as_deref(), Some(id));
            assert_eq!(s.selected.as_deref(), Some(Path::new(file)));
            assert_eq!(s.history[0].id, id);
            let row = &s.rows[s.motion.diff_row.unwrap()];
            assert_eq!(row.new.as_ref().unwrap().number, line);
            assert_eq!(
                s.content.as_bytes(),
                git(&root, &["show", &format!("{id}:{file}")])
            );
        });
    };
    check(cx, first_id.trim(), "b.txt", 8);
    click(cx, "code");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    open(cx, 14);
    cx.simulate_keystrokes("enter");
    check(cx, renamed_id.trim(), path, 15);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn settings_never_show_git_line_counts_or_lose_review_state(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let before = git(&root, &["status", "--porcelain"]);
    let (view, cx) = open_comparison(cx, &root);
    let check_pane = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let pane = cx.debug_bounds("settings-content").unwrap();
        let bottom = cx.update(|w, _| w.viewport_size().height);
        assert!(
            (pane.bottom() - bottom).abs() <= px(1.),
            "Settings lost space to the previous review status: {pane:?} / {bottom:?}"
        );
    };
    // The first entry is a deletion, the next one has a normal line count.
    for (i, id) in ["file-0", "file-1"].into_iter().enumerate() {
        click(cx, id);
        poll_until(&view, cx, |s| {
            s.content_loaded
                && s.selected.as_deref() == Some(Path::new(if i == 0 { "a.txt" } else { "b.txt" }))
        });
        if i == 1 {
            cx.simulate_keystrokes("f7");
            cx.run_until_parked();
        }
        let review = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let s = view.read(cx);
                assert!(
                    s.page == Page::Compare && s.status.ends_with(" 行"),
                    "{}",
                    s.status
                );
                (
                    s.selected.clone(),
                    s.content.clone(),
                    s.status.clone(),
                    s.session.key(),
                    s.change_index,
                    s.display.offset.get(),
                    s.active_compare.clone(),
                )
            })
        };
        let saved = review(cx);
        if i == 0 {
            click(cx, "settings");
        } else {
            cx.simulate_keystrokes("cmd-,");
        }
        check_pane(cx);
        click(cx, "settings-languages");
        check_pane(cx);
        super::config::reveal_tool(cx, "languages-advanced");
        click(cx, "languages-advanced");
        check_pane(cx);
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("SDK");
        check_pane(cx);
        click(cx, "settings-general");
        check_pane(cx);
        if i == 0 {
            cx.simulate_keystrokes("escape");
        } else {
            click(cx, "settings");
        }
        cx.run_until_parked();
        assert_eq!(review(cx), saved);
    }
    cx.simulate_keystrokes("cmd-,");
    check_pane(cx);
    click(cx, "back-workspace");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Compare));
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
}
