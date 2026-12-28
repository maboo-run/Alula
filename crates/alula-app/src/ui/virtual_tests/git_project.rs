use super::compare::{git, repository};
use super::*;
use alula_core::DiffTarget;
use std::path::Path;

fn scroll_diff(cx: &mut gpui::VisualTestContext, cell: &'static str, x: f32, y: f32) {
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    for delta in [point(px(0.), px(-y)), point(px(-x), px(0.))] {
        let position = cx.debug_bounds(cell).unwrap().center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(delta),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn project_tabs_restore_independent_history_and_reversed_comparison(cx: &mut TestAppContext) {
    let (first, second) = (repository(), repository());
    let a = first.path().canonicalize().unwrap();
    let b = second.path().canonicalize().unwrap();
    git(&a, &["commit", "-qam", "later revision"]);
    let revision = |path: &Path, name| {
        String::from_utf8(git(path, &["rev-parse", name]))
            .unwrap()
            .trim()
            .to_owned()
    };
    let commit = DiffTarget::Commit(revision(&a, "HEAD^"));
    let reversed = DiffTarget::Between {
        old: revision(&b, "HEAD"),
        new: revision(&b, "base"),
    };
    let state = |path: &Path| {
        (
            revision(path, "HEAD"),
            git(path, &["status", "--porcelain"]),
        )
    };
    let before = (state(&a), state(&b));
    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1400.), px(1100.)));
    for root in [&a, &b] {
        cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
        poll_until(&view, cx, |s| {
            s.root.as_ref() == Some(root) && s.snapshot.is_some() && !s.busy
        });
    }
    // Both repositories have b.txt. Check the revisions and rendered line as
    // well as the path so a different project's scroll handle cannot pass.
    let position = |cx: &mut gpui::VisualTestContext, root: &Path, target: &DiffTarget, cell| {
        let offsets = cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.root.as_deref(), Some(root));
            assert!(s.content_loaded && !s.busy && !s.comparison.loading);
            assert_eq!(s.selected.as_deref(), Some(Path::new("b.txt")));
            assert_eq!(s.display.target.as_ref(), Some(target));
            assert_eq!(s.change_index, 1);
            let filter = s.review_filter.read(cx).value();
            if let DiffTarget::Commit(id) = target {
                assert!(s.page == Page::History && s.return_page == Page::Changes);
                assert_eq!(s.selected_commit.as_ref(), Some(id));
                assert_eq!(s.history[1].id, *id);
                assert_eq!(filter.as_str(), "b.txt");
                assert_eq!(s.comparison.tree.len(), 1);
                assert!(s.content.contains("second") && !s.content.starts_with("local"));
            } else {
                assert!(s.page == Page::Compare && s.comparison.reversed);
                assert!(filter.is_empty() && s.old_text.contains("second"));
                assert_eq!(s.comparison.tree.len(), 2);
            }
            let y = s.diff_scroll.0.borrow().base_handle.offset().y;
            assert!(y < px(-200.) && s.display.offset.get() > 0.);
            (y, s.display.offset.get())
        });
        (offsets, cx.debug_bounds(cell).unwrap().top())
    };

    click(cx, "project-label-0");
    poll_until(&view, cx, |s| {
        s.root.as_ref() == Some(&a) && s.snapshot.is_some() && !s.busy
    });
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 3);
    click(cx, "history-1");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    click(cx, "change-filter");
    cx.simulate_input("b.txt");
    cx.run_until_parked();
    click(cx, "file-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("second")
    });
    click(cx, "cell-1-3");
    scroll_diff(cx, "cell-1-91", 62., 84.5);
    let history = position(cx, &a, &commit, "cell-1-91");

    click(cx, "project-label-1");
    poll_until(&view, cx, |s| {
        s.root.as_ref() == Some(&b) && s.snapshot.is_some() && !s.busy
    });
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "direct-compare");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.page == Page::Compare && s.content_loaded);
    click(cx, "swap-compare");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "gone\n");
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.old_text.contains("second")
    });
    scroll_diff(cx, "cell-0-91", 119., 15.5);
    let branch = position(cx, &b, &reversed, "cell-0-91");
    assert_ne!(history.0, branch.0);

    for _ in 0..2 {
        for (label, root, target, cell, expected) in [
            ("project-label-0", &a, &commit, "cell-1-91", history),
            ("project-label-1", &b, &reversed, "cell-0-91", branch),
        ] {
            click(cx, label);
            // The first rendered frame must not wait for a Git response.
            assert_eq!(position(cx, root, target, cell), expected);
            poll_until(&view, cx, |s| s.automatic_refresh.is_none() && !s.busy);
            assert_eq!(position(cx, root, target, cell), expected);
        }
    }
    assert_eq!((state(&a), state(&b)), before);
    click(cx, "project-label-0");
    git(&b, &["update-ref", "refs/heads/base", "HEAD"]);
    click(cx, "project-label-1");
    poll_until(&view, cx, |s| {
        s.comparison
            .summary
            .as_ref()
            .is_some_and(|c| c.old == c.new)
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.selected.is_none() && s.compared_files.is_empty() && !s.content_loaded);
    });
    click(cx, "project-label-0");
    assert_eq!(position(cx, &a, &commit, "cell-1-91"), history);
}

#[gpui::test]
fn project_history_keeps_both_lists_and_the_return_from_source(cx: &mut TestAppContext) {
    let (first, second) = (repository(), repository());
    let a = first.path().canonicalize().unwrap();
    let b = second.path().canonicalize().unwrap();
    for _ in 0..15 {
        git(&a, &["commit", "--allow-empty", "-qm", "older"]);
    }
    for i in 0..44 {
        std::fs::write(a.join(format!("z{i}.txt")), "added\n").unwrap();
    }
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "many files"]);
    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1400.), px(1100.)));
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(a.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some());
    click(cx, "git");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 18);
    click(cx, "history-0");
    poll_until(&view, cx, |s| s.page == Page::History && s.content_loaded);
    click(cx, "change-filter");
    cx.simulate_input("txt");
    cx.run_until_parked();
    for id in ["file-0", "history-0", "diff-1"] {
        let position = cx.debug_bounds(id).unwrap().center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-262.5))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    }
    let offsets = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.page == Page::History && s.content_loaded && !s.comparison.loading);
            assert_eq!(s.review_filter.read(cx).value().as_str(), "txt");
            assert_eq!(s.comparison.tree.len(), 45);
            [&s.review_scroll, &s.drawers.history_scroll, &s.diff_scroll]
                .map(|handle| handle.0.borrow().base_handle.offset().y)
        })
    };
    let expected = offsets(cx);
    assert!(expected.iter().all(|&y| y < px(-150.)), "{expected:?}");
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(b.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some());
    click(cx, "project-label-0");
    assert_eq!(offsets(cx), expected);
    click(cx, "compare-worktree");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    click(cx, "project-label-1");
    click(cx, "project-label-0");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    click(cx, "git");
    assert_eq!(offsets(cx), expected);
    click(cx, "project-label-1");
    click(cx, "close-project-1");
    assert_eq!(offsets(cx), expected);
    click(cx, "close-project-0");
    cx.update(|_, cx| assert!(view.read(cx).projects.is_empty()));
    cx.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&a), w, cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code && s.selected_commit.is_none());
    });
    assert!(git(&a, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn project_worktree_refreshes_the_painted_diff_after_an_external_edit(cx: &mut TestAppContext) {
    let (first, second) = (repository(), repository());
    let a = first.path().canonicalize().unwrap();
    let b = second.path().canonicalize().unwrap();
    let path = a.join("b.txt");
    let original = std::fs::read_to_string(&path)
        .unwrap()
        .replace("line 150\n", "changed\n");
    std::fs::write(&path, &original).unwrap();
    let index = git(&a, &["ls-files", "-s"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(a.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some());
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    let offset = cx.update(|_, cx| view.read(cx).diff_scroll.0.borrow().base_handle.offset().y);
    assert!(offset < px(-300.));
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(b.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some());
    click(cx, "project-label-0");
    let check = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.page == Page::Changes && s.content_loaded);
            assert_eq!(s.content, original);
            assert_eq!(s.change_index, 1);
            assert_eq!(s.diff_scroll.0.borrow().base_handle.offset().y, offset);
        })
    };
    check(cx);
    cx.update(|_, cx| assert!(!view.read(cx).can_stage_file()));
    poll_until(&view, cx, |s| s.automatic_refresh.is_none());
    check(cx);
    cx.update(|_, cx| assert!(view.read(cx).can_stage_file()));
    click(cx, "project-label-1");
    std::fs::write(&path, "changed while away\n").unwrap();
    click(cx, "project-label-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "changed while away\n"
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).change_index, 0));
    assert_eq!(git(&a, &["ls-files", "-s"]), index);
}
