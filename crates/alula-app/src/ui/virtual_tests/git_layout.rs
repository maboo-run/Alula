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
