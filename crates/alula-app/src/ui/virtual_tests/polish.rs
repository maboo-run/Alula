//! Workbench chrome, shortcut discovery and file tab menus.
use super::*;
use gpui::MouseButton;
use std::path::Path;

fn right_click(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let p = cx.debug_bounds(id).unwrap().center();
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn project_guide_and_navigation_groups_fit_resizes(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _dir = test_repo(&view, cx);
    for width in [1400., 780., 1240.] {
        cx.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.settings.theme = if width < 1000. {
                    alula_platform::Theme::Dark
                } else {
                    alula_platform::Theme::Light
                };
                s.apply_theme(w, cx);
            })
        });
        cx.simulate_resize(size(px(width), px(650.)));
        cx.run_until_parked();
        let [logo, quick, search, git, declaration, implementation] = [
            "start-watermark",
            "start-quick",
            "start-search",
            "start-git",
            "start-declaration",
            "start-implementation",
        ]
        .map(|id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
        });
        assert!(logo.bottom() <= quick.top() && quick.bottom() <= search.top());
        for action in [quick, search, git] {
            assert_eq!(action.size.height, px(34.));
        }
        assert!(search.right() <= git.left() && git.right() < px(width));
        assert!(
            declaration.top() >= search.bottom() && declaration.bottom() <= implementation.top()
        );
        assert!(implementation.bottom() < px(650.));
        assert!(quick.left() > cx.debug_bounds("sidebar-pane").unwrap().right());
    }
    click(cx, "start-quick");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::QuickOpen));
    cx.simulate_keystrokes("escape");
    click(cx, "start-search");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Search));
    cx.simulate_keystrokes("escape");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    for width in [790., 1080., 1400.] {
        cx.simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
        let controls = [
            "sidebar-toggle",
            "navigate-back",
            "navigate-forward",
            "project-0",
            "add-project",
            "direct-compare",
            "branch-picker",
            "toolbar-separator",
            "search-project",
            "terminal",
            "refresh",
            "settings",
        ]
        .map(|id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
        });
        for pair in controls.windows(2) {
            assert!(pair[0].right() <= pair[1].left(), "{pair:?}");
        }
        assert!(controls[11].right() <= px(width));
        assert_eq!(controls[7].size.width, px(1.));
        let footer = [
            "status-line",
            "wrap-code",
            "toggle-minimap",
            "source-lock",
            "expand-reader",
        ]
        .map(|id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
        });
        for pair in footer.windows(2) {
            assert!(pair[0].right() <= pair[1].left(), "{pair:?}");
        }
        assert!(footer.last().unwrap().right() <= px(width));
        assert!(cx.debug_bounds("blame").is_none());
        let stripe = cx.debug_bounds("active-tab-line").unwrap();
        let tab = cx.debug_bounds("tab-container-0").unwrap();
        assert_eq!(stripe.size.height, px(2.));
        assert!(tab.contains(&stripe.center()));
    }
    for active in [true, false] {
        click(cx, "source-lock");
        click(cx, "wrap-code");
        click(cx, "toggle-minimap");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.soft_wrap, active);
            assert_eq!(s.soft_wrap, s.tools.editing);
            assert_eq!(s.soft_wrap, s.settings.hide_minimap);
        });
    }
}

#[gpui::test]
fn alula_project_tabs_scroll_in_one_row(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repos: Vec<_> = (0..7).map(|_| test_repo(&view, cx)).collect();
    let roots: Vec<_> = repos
        .iter()
        .map(|r| r.path().canonicalize().unwrap())
        .collect();
    cx.simulate_resize(size(px(1000.), px(650.)));
    cx.run_until_parked();
    let scroll = cx.update(|_, cx| view.read(cx).project_tabs_scroll.clone());
    let strip = scroll.bounds();
    let plus = cx.debug_bounds("add-project").unwrap();
    let bar = cx.debug_bounds("workspace-toolbar").unwrap();
    assert!(scroll.max_offset().width > px(0.) && strip.right() <= plus.left());
    assert!(bar.size.height <= px(46.) && bar.contains(&plus.center()));
    for (dx, id, index) in [
        (2000., "project-label-0", 0),
        (-2000., "project-label-6", 6),
        (2000., "project-label-0", 0),
    ] {
        cx.simulate_event(ScrollWheelEvent {
            position: strip.center(),
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        let label = cx.debug_bounds(id).unwrap();
        assert!(strip.contains(&label.center()) && bar.contains(&label.center()));
        assert_eq!(cx.debug_bounds("add-project").unwrap(), plus);
        click(cx, id);
        poll_until(&view, cx, |s| {
            !s.busy && s.root.as_ref() == Some(&roots[index])
        });
        cx.update(|_, cx| assert_eq!(view.read(cx).projects, roots));
    }
    click(cx, "close-project-0");
    poll_until(&view, cx, |s| !s.busy && s.root.as_ref() == roots.last());
    cx.update(|_, cx| assert_eq!(view.read(cx).projects, roots[1..]));
}

#[gpui::test]
fn file_actions_use_the_clicked_tab_and_keep_dirty_drafts(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    for (id, path) in [("file-0", "a.go"), ("file-1", "b.go")] {
        click(cx, id);
        poll_until(&view, cx, |s| {
            s.content_loaded && s.selected.as_deref() == Some(Path::new(path))
        });
        if path == "a.go" {
            click(cx, "keep-tab-0");
        }
    }
    cx.update(|_, cx| assert_eq!(view.read(cx).reading.tabs.paths().len(), 2));
    click(cx, "source-lock");
    cx.simulate_input("draft ");
    cx.run_until_parked();
    right_click(cx, "tab-container-0");
    assert!(cx.debug_bounds("menu-reveal-file").is_some());
    click(cx, "menu-copy-path");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            repo.path()
                .canonicalize()
                .unwrap()
                .join("a.go")
                .display()
                .to_string()
                .replace(std::path::MAIN_SEPARATOR, "/")
        );
        assert_eq!(view.read(cx).selected.as_deref(), Some(Path::new("b.go")));
        assert_eq!(
            view.read(cx).toast.as_ref().unwrap().1.as_ref(),
            "已复制路径"
        );
    });
    right_click(cx, "tab-container-0");
    click(cx, "tab-close-right");
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.tabs.paths().len(), 2);
        assert!(s.tools.modified && s.reader.read(cx).value().starts_with("draft "));
    });
    right_click(cx, "tab-container-0");
    click(cx, "tab-close-right");
    answer_dialog(cx, "保存");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.reading.tabs.paths().len() == 1 && !s.busy
    });
    assert!(
        std::fs::read_to_string(repo.path().join("b.go"))
            .unwrap()
            .starts_with("draft ")
    );
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.starts_with("draft ")
    });
    right_click(cx, "tab-container-0");
    click(cx, "tab-close-others");
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.reading.tabs.paths().len() == 1
            && s.selected.as_deref() == Some(Path::new("a.go"))
    });
    right_click(cx, "file-1");
    click(cx, "menu-copy-relative");
    cx.update(|_, cx| {
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "b.go");
        assert_eq!(
            view.read(cx).toast.as_ref().unwrap().1.as_ref(),
            "已复制相对路径"
        );
    });
    assert!(cx.debug_bounds("feedback-toast").is_some());
}

#[gpui::test]
fn review_copy_feedback_preserves_working_tree(cx: &mut TestAppContext) {
    let dir = compare::repository();
    let root = dir.path().canonicalize().unwrap();
    let before = compare::git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "start-git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    right_click(cx, "cell-1-1");
    cx.simulate_keystrokes("down down down down enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "local");
        assert_eq!(
            view.read(cx).toast.as_ref().unwrap().1.as_ref(),
            "已复制此行代码"
        );
    });
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.history.len() == 2);
    right_click(cx, "history-1");
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            s.history[1].id
        );
        assert_eq!(s.toast.as_ref().unwrap().1.as_ref(), "已复制提交号");
    });
    assert_eq!(compare::git(&root, &["status", "--porcelain"]), before);
}
