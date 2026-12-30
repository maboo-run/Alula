use super::compare::{git, repository};
use super::*;
use gpui::VisualTestContext;
use std::time::Duration;

#[gpui::test]
fn workbench_emoji_drawer_and_table_at_bottom(cx: &mut TestAppContext) {
    let raw = format!(
        "# :sparkles: Title `:rocket:`\n\n{}\n| A | B |\n| --- | --- |\n| 1 | 2 |",
        "paragraph\n".repeat(60)
    );
    let (view, win, _repo) = super::markdown_editing::note(cx, &raw);
    win.simulate_resize(size(px(1280.), px(920.)));
    click(win, "drawer");
    poll_until(&view, win, |s| !s.drawers.outline.is_empty());
    win.update(|_, cx| assert_eq!(view.read(cx).drawers.outline[0].label, "✨ Title :rocket:"));
    click(win, "outline-0");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    let at = crate::ui::live_markdown::FRAME.with_borrow(|f| f.tables.last().unwrap().0.center());
    win.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    win.run_until_parked();
    let card = win.debug_bounds("bounded-menu").unwrap();
    assert!(card.bottom() <= win.debug_bounds("markdown-editor").unwrap().bottom() - px(8.));
    assert!(win.debug_bounds("md-select-all").unwrap().bottom() <= card.bottom());
    win.simulate_keystrokes("escape");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).tools.menu.is_none()));
}

#[gpui::test]
fn workbench_filters_multiselect_reverse_keyboard_and_clear(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let temp = test_repo(&view, win);
    for (name, text) in [
        ("a.go", "package p\nfunc target() { target() /* target */ }"),
        ("test_x.py", "target()"),
        ("clientMockImpl.ts", "target()"),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 4);
    win.update(|w, cx| view.update(cx, |s, cx| s.show_overlay(Overlay::Search, w, cx)));
    win.simulate_input("target");
    win.run_until_parked();
    win.executor().advance_clock(Duration::from_millis(180));
    poll_until(&view, win, |s| s.reading.preview.is_some());
    for id in [
        "filter-definition",
        "filter-test",
        "filter-mock",
        "filter-comment",
        "filter-call",
    ] {
        click(win, id);
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).search_hits.len(), 1, "{id}"));
        let badge = match id {
            "filter-mock" => "badge-filter-mock-0",
            "filter-comment" => "badge-filter-comment-0",
            "filter-test" => "badge-filter-test-0",
            "filter-call" => "badge-filter-call-0",
            _ => "badge-filter-definition-0",
        };
        assert!(win.debug_bounds(badge).is_some(), "{id}");
        click(win, id);
        win.update(|_, cx| assert_eq!(view.read(cx).search_hits.len(), 5));
    }
    click(win, "filter-test");
    click(win, "filter-comment");
    win.simulate_keystrokes("down");
    poll_until(&view, win, |s| {
        s.reading.hit == 1 && s.reading.preview.is_some()
    });
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).search_hits[1].path.to_str(),
            Some("test_x.py")
        )
    });
    click(win, "filter-all");
    win.update(|_, cx| assert_eq!(view.read(cx).search_hits.len(), 5));
    click(win, "project-query");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("no_results_for_this_word");
    win.run_until_parked();
    win.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, win, |s| {
        s.search_hits.is_empty() && !s.lookup.loading && s.reading.preview.is_none()
    });
    win.simulate_keystrokes("escape");
}

#[gpui::test]
fn workbench_sticky_scroll_toggle_jump_and_switch(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!(
        "class Group:\n    def run(self):\n{}\n{}",
        "        pass\n".repeat(90),
        "# outside\n".repeat(80)
    );
    std::fs::write(repo.path().join("nested.py"), text).unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| {
        s.content_loaded && s.drawers.outline.len() >= 2
    });
    assert!(win.debug_bounds("sticky-1").is_none());
    let pane =
        |win: &mut VisualTestContext| win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let unpinned = pane(win);
    let position = unpinned.center();
    let scroll = |win: &mut VisualTestContext, dy: f32| {
        win.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    scroll(win, -500.);
    assert_eq!(pane(win), unpinned);
    assert!(win.debug_bounds("sticky-0").is_some());
    assert!(win.debug_bounds("sticky-1").is_some());
    for enabled in [false, true] {
        click(win, "settings");
        click(win, "settings-editor");
        click(win, "sticky-symbols");
        click(win, "settings");
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).settings.sticky_symbols, enabled));
        let current = pane(win);
        let lane = win.debug_bounds("source-gutter").unwrap();
        for rect in [current, lane] {
            assert_eq!(rect.top(), unpinned.top());
            assert_eq!(rect.size.height, unpinned.size.height);
        }
        if enabled {
            assert_eq!(
                win.debug_bounds("sticky-reader").unwrap().top(),
                current.top()
            );
        }
    }
    win.simulate_resize(size(px(1200.), px(740.)));
    win.run_until_parked();
    let number = win.debug_bounds("sticky-line-2").unwrap();
    let lane = win.debug_bounds("source-numbers").unwrap();
    assert_eq!((number.left(), number.right()), (lane.left(), lane.right()));
    let class = win.debug_bounds("sticky-0").unwrap();
    let method = win.debug_bounds("sticky-1").unwrap();
    assert_eq!(class.top(), pane(win).top());
    assert_eq!(class.bottom(), method.top());
    assert!(win.debug_bounds("sticky-source-class Group:").is_some());
    assert!(
        win.debug_bounds("sticky-source-    def run(self):")
            .is_some()
    );
    click(win, "sticky-1");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 1);
        assert!(s.viewport.row_y(false, 1) >= s.viewport.row_height());
    });
    scroll(win, 5000.);
    let reset_top = pane(win).top();
    scroll(win, -500.);
    assert_eq!(pane(win).top(), reset_top);
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.selected.as_deref() == Some("a.go".as_ref())
    });
    win.run_until_parked();
    assert_eq!(pane(win).top(), reset_top);
}

#[gpui::test]
fn workbench_branch_labels_and_tree_create_cancel_delete(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let name = "feature_gg_project_long_name_with_underscores_supply";
    git(&root, &["branch", "-m", name]);
    for i in 0..12 {
        git(&root, &["branch", &format!("topic_{i}_py")]);
    }
    let target = tempfile::tempdir().unwrap();
    let path = target.path().canonicalize().unwrap().join("new tree");
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    let hover = |win: &mut VisualTestContext, id: &'static str| {
        let label = win.debug_bounds(id).unwrap();
        assert!(label.size.height >= px(18.));
        win.simulate_mouse_move(label.center(), None, Modifiers::default());
        win.run_until_parked();
        win.executor().advance_clock(Duration::from_millis(700));
        win.run_until_parked();
    };
    hover(win, "branch-button-label");
    click(win, "branch-picker");
    hover(win, "branch-current");
    assert!(
        win.debug_bounds("full-branch-feature_gg_project_long_name_with_underscores_supply")
            .is_some()
    );
    hover(win, "branch-name-1");
    assert!(
        win.debug_bounds("full-branch-feature_gg_project_long_name_with_underscores_supply")
            .is_some()
    );
    assert!(
        win.debug_bounds("branch-entry-8").unwrap().bottom()
            <= win.debug_bounds("branch-card").unwrap().bottom() - px(10.)
    );
    let list = win.debug_bounds("branch-entry-5").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-600.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let last = win.debug_bounds("branch-entry-16").unwrap();
    assert!(last.bottom() <= win.debug_bounds("branch-card").unwrap().bottom() - px(10.));
    win.simulate_click(point(px(60.), px(640.)), Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 1);
    assert!(win.debug_bounds("remove-tree-0").is_none());
    click(win, "return-refs");
    click(win, "branch-action-6");
    click(win, "add-tree");
    click(win, "tree-path");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(path.to_str().unwrap());
    click(win, "tree-branch");
    win.simulate_input("workbench/topic");
    click(win, "create-tree");
    poll_until(&view, win, |s| !s.busy && s.worktrees.len() == 2);
    assert_eq!(
        git(&path, &["branch", "--show-current"]),
        b"workbench/topic\n"
    );
    click(win, "remove-tree-1");
    click(win, "prompt-choice-0");
    assert!(path.exists());
    std::fs::write(path.join("dirty"), "keep").unwrap();
    click(win, "remove-tree-1");
    answer_dialog(win, "删除工作树");
    poll_until(&view, win, |s| {
        !s.busy && s.tree_error.as_ref().is_some_and(|e| e.contains("未跟踪"))
    });
    assert_eq!(std::fs::read_to_string(path.join("dirty")).unwrap(), "keep");
    std::fs::remove_file(path.join("dirty")).unwrap();
    click(win, "remove-tree-1");
    click(win, "prompt-choice-1");
    poll_until(&view, win, |s| !s.busy && s.worktrees.len() == 1);
    assert!(!path.exists());
    click(win, "add-tree");
    click(win, "tree-existing");
    click(win, "tree-path");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(path.to_str().unwrap());
    click(win, "tree-branch");
    win.simulate_input("not-here");
    win.simulate_keystrokes("enter");
    assert!(!path.exists());
    click(win, "create-tree");
    poll_until(&view, win, |s| !s.busy && s.tree_error.is_some());
    assert!(win.debug_bounds("tree-error").is_some());
    click(win, "tree-branch");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("base");
    win.simulate_keystrokes("enter");
    assert!(!path.exists());
    click(win, "create-tree");
    poll_until(&view, win, |s| !s.busy && s.worktrees.len() == 2);
    assert_eq!(git(&path, &["branch", "--show-current"]), b"base\n");
    click(win, "open-tree-1");
    poll_until(&view, win, |s| {
        !s.busy && s.root.as_ref() == Some(&path) && s.snapshot.is_some()
    });
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 2);
    click(win, "open-tree-0");
    poll_until(&view, win, |s| !s.busy && s.root.as_ref() == Some(&root));
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 2);
    click(win, "remove-tree-1");
    answer_dialog(win, "删除工作树");
    poll_until(&view, win, |s| !s.busy && s.worktrees.len() == 1);
    win.update(|_, cx| assert!(!view.read(cx).projects.contains(&path)));
    win.simulate_keystrokes("escape escape");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
}

#[gpui::test]
fn workbench_sticky_uses_visible_rows_and_unsaved_definition(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let source = format!(
        "package p\nfunc Run() {{\n{}}}\n{}",
        "    call()\n".repeat(90),
        "// after\n".repeat(90)
    );
    let file = repo.path().join("a.go");
    std::fs::write(&file, &source).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.folding.blocks.contains_key(&1) && !s.drawers.outline.is_empty()
    });
    let pane =
        |win: &mut VisualTestContext| win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let start = pane(win);
    let scroll = |win: &mut VisualTestContext, amount: f32| {
        win.simulate_event(ScrollWheelEvent {
            position: start.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(amount))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    click(win, "fold-row-1");
    scroll(win, -380.);
    assert_eq!(pane(win).top(), start.top());
    win.update(|_, cx| assert!(view.read(cx).viewport.first_visible() > 90));
    scroll(win, 5000.);
    click(win, "fold-row-1");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up");
    win.simulate_input("// draft\n");
    poll_until(&view, win, |s| {
        s.tools.modified
            && s.drawers
                .outline
                .first()
                .is_some_and(|i| i.target.position.row == 2)
    });
    scroll(win, -430.);
    assert_eq!(pane(win), start);
    assert!(win.debug_bounds("sticky-source-func Run() {").is_some());
    assert!(win.debug_bounds("sticky-colored-2").is_some());
    let label = win.debug_bounds("sticky-line-3").unwrap();
    assert_eq!(
        label.right(),
        win.debug_bounds("source-numbers").unwrap().right()
    );
    click(win, "sticky-line-3");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing && s.tools.modified);
        let reader = s.reader.read(cx);
        assert_eq!(reader.cursor(), reader.value().find("Run").unwrap());
        assert_eq!(reader.cursor_position().line, 2);
    });
    assert_eq!(std::fs::read_to_string(file).unwrap(), source);
}

#[gpui::test]
fn workbench_tree_compact_card_ref_picker_and_relative_checkout(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["update-ref", "refs/remotes/origin/review", "HEAD"]);
    git(&root, &["branch", "review"]);
    for i in 0..9 {
        git(&root, &["branch", &format!("other-{i}")]);
    }
    git(&root, &["tag", "review", "base"]);
    let expected = git(&root, &["rev-parse", "base"]);
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1100.), px(720.)));
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 1);
    assert!(win.debug_bounds("tree-card").unwrap().size.height < px(180.));
    click(win, "add-tree");
    let card = win.debug_bounds("tree-card").unwrap();
    let button = win.debug_bounds("create-tree").unwrap();
    let cancel = win.debug_bounds("cancel-tree").unwrap();
    assert_eq!(button.size.height, px(24.));
    assert_eq!(cancel.size.height, button.size.height);
    assert!(cancel.right() < button.left() && cancel.top() == button.top());
    assert!((px(8.)..px(32.)).contains(&(card.bottom() - button.bottom())));
    win.simulate_input("feature/check");
    win.simulate_keystrokes("tab cmd-a backspace");
    click(win, "create-tree");
    poll_until(&view, win, |s| {
        !s.busy && s.tree_error.as_ref().is_some_and(|e| e.contains("路径"))
    });
    click(win, "tree-path");
    win.simulate_input("./nested/临时 目录");
    win.run_until_parked();
    let target = root.join("nested/临时 目录");
    assert!(win.debug_bounds("tree-target").is_some());
    assert!(
        win.debug_bounds("tree-target").unwrap().bottom()
            < win.debug_bounds("tree-base").unwrap().top()
    );
    click(win, "tree-base");
    win.run_until_parked();
    let position = win.debug_bounds("tree-ref-4").unwrap().center();
    win.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-640.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(win.debug_bounds("tree-ref-14").unwrap().bottom() <= px(720.));
    win.simulate_input("missing");
    win.run_until_parked();
    assert!(win.debug_bounds("tree-no-refs").is_some());
    win.simulate_keystrokes("escape");
    click(win, "tree-existing");
    click(win, "tree-branch");
    win.simulate_input("origin/review");
    win.run_until_parked();
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("base");
    win.run_until_parked();
    click(win, "tree-ref-0");
    click(win, "tree-new");
    click(win, "tree-base");
    win.simulate_input("review");
    win.run_until_parked();
    assert!(win.debug_bounds("tree-ref-2").is_some());
    win.simulate_keystrokes("down up down down enter");
    win.run_until_parked();
    assert!(!target.exists());
    click(win, "create-tree");
    poll_until(&view, win, |s| !s.busy && s.worktrees.len() == 2);
    assert_eq!(git(&target, &["rev-parse", "HEAD"]), expected);
    assert_eq!(
        git(&target, &["branch", "--show-current"]),
        b"feature/check\n"
    );
    click(win, "remove-tree-1");
    answer_dialog(win, "删除工作树");
    poll_until(&view, win, |s| !s.busy && s.worktrees.len() == 1);
    click(win, "add-tree");
    click(win, "cancel-tree");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.tree_form.is_none() && s.worktrees.is_empty());
    });
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 1);
    assert!(win.debug_bounds("tree-card").unwrap().size.height < px(180.));
}

#[gpui::test]
fn workbench_two_line_tree_rows_show_git_identity_and_full_tooltips(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder
        .path()
        .canonicalize()
        .unwrap()
        .join("目录 with space ".repeat(8));
    let branch = format!("topic/{}", "long_name_".repeat(12));
    git(
        &root,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            path.to_str().unwrap(),
            "HEAD",
        ],
    );
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 2);
    let card = win.debug_bounds("tree-card").unwrap();
    let name = win.debug_bounds("tree-name-1-short").unwrap();
    let directory = win.debug_bounds("tree-path-1-short").unwrap();
    let delete = win.debug_bounds("remove-tree-1").unwrap();
    assert!(card.size.height < px(220.));
    assert!(
        name.bottom() <= directory.top()
            && name.right() < delete.left()
            && directory.right() < delete.left()
    );
    assert!((delete.center().y - (name.top() + directory.bottom()) / 2.).abs() <= px(2.));
    for (row, id) in [(name, "tree-name-tip-1"), (directory, "tree-path-tip-1")] {
        win.simulate_mouse_move(row.center(), None, Modifiers::default());
        win.executor().advance_clock(Duration::from_millis(750));
        win.run_until_parked();
        assert!(win.debug_bounds(id).is_some(), "{id}");
    }
    win.simulate_click(directory.center(), Modifiers::default());
    poll_until(&view, win, |s| !s.busy && s.root.as_ref() == Some(&path));
}

#[gpui::test]
fn workbench_tree_backdrop_dismisses_all_levels_and_back_tracks_entry(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    let outside = |win: &mut VisualTestContext| {
        win.simulate_click(point(px(40.), px(550.)), Modifiers::default());
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.overlay == Overlay::None);
            assert!(s.tree_form.is_none() && s.tree_error.is_none() && s.worktrees.is_empty());
        });
    };
    for depth in 0..3 {
        click(win, "branch-picker");
        click(win, "branch-action-6");
        poll_until(&view, win, |s| s.worktrees.len() == 1);
        if depth >= 1 {
            click(win, "add-tree");
        }
        if depth == 2 {
            click(win, "tree-base");
        }
        outside(win);
    }
    click(win, "branch-picker");
    click(win, "branch-action-6");
    click(win, "add-tree");
    click(win, "tree-base");
    click(win, "return-refs");
    click(win, "tree-branch");
    click(win, "return-refs");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Worktrees && s.tree_form.is_none());
    });
    click(win, "return-refs");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Branches));
    for key in [false, true] {
        assert!(win.debug_bounds("branch-action-7").is_none());
        click(win, "branch-action-6");
        click(win, "add-tree");
        win.update(|_, cx| assert!(view.read(cx).tree_form.is_some()));
        click(win, "tree-base");
        if key {
            win.simulate_keystrokes("escape");
        } else {
            click(win, "return-refs");
        }
        click(win, "tree-branch");
        if key {
            win.simulate_keystrokes("escape");
        } else {
            click(win, "return-refs");
        }
        win.run_until_parked();
        win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Worktrees));
        click(win, "return-refs");
    }
    click(win, "branch-action-6");
    click(win, "add-tree");
    click(win, "create-tree");
    win.update(|_, cx| assert!(view.read(cx).tree_error.is_some()));
    outside(win);
    for close_button in [true, false] {
        click(win, "branch-picker");
        click(win, "branch-action-6");
        click(win, "add-tree");
        click(win, "tree-base");
        if close_button {
            click(win, "close-worktrees");
            win.update(|_, cx| {
                let s = view.read(cx);
                assert!(s.overlay == Overlay::None && s.tree_form.is_none());
            });
        } else {
            outside(win);
        }
    }
    click(win, "branch-picker");
    outside(win);
}

#[gpui::test]
fn workbench_sticky_fractional_scroll_pushes_out_without_reflow(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let source = format!(
        "package p\n\nfunc Long() {{\n{}}}\n{}",
        "    call()\n".repeat(50),
        "// rest\n".repeat(80)
    );
    std::fs::write(repo.path().join("a.go"), source).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && !s.drawers.outline.is_empty()
    });
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let gutter = win.debug_bounds("source-numbers").unwrap();
    let (h, end) = win.update(|_, cx| {
        let s = view.read(cx);
        (s.viewport.row_height(), s.drawers.outline[0].end_row)
    });
    assert!(h > 10.);
    let scroll_to = |win: &mut VisualTestContext, top: f32| {
        let current = win.update(|_, cx| f32::from(view.read(cx).reader.read(cx).scroll_top()));
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(current - top))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).reading.bounds[0].get(), pane));
        assert_eq!(win.debug_bounds("source-numbers").unwrap(), gutter);
    };
    let first = crate::ui::viewport::READER_INSET + 2. * h;
    scroll_to(win, first - 2.);
    assert!(win.debug_bounds("sticky-0").is_none());
    scroll_to(win, first + 2.);
    let line = win.debug_bounds("sticky-0").unwrap();
    assert_eq!(line.top(), pane.top());
    assert!((line.size.height - px(h)).abs() <= px(1.));
    let before = win.update(|_, cx| view.read(cx).reader.read(cx).scroll_top());
    win.simulate_event(ScrollWheelEvent {
        position: line.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-h))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).scroll_top() > before));
    let bottom = crate::ui::viewport::READER_INSET + (end + 1) as f32 * h;
    for fraction in [0.75, 0.5, 0.25, 0.65] {
        scroll_to(win, bottom - fraction * h);
        let visible = win.debug_bounds("sticky-0").unwrap();
        assert_eq!(visible.top(), pane.top());
        assert!((visible.size.height - px(h * fraction)).abs() <= px(1.));
        let ink = win.debug_bounds("sticky-source-func Long() {").unwrap();
        assert!(ink.top() < visible.top());
        assert!((ink.bottom() - visible.bottom()).abs() <= px(1.));
    }
    scroll_to(win, bottom + 3.);
    win.simulate_click(line.center(), Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).viewport.first_visible() > end));
    scroll_to(win, first + h);
    click(win, "sticky-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 2);
        assert!(s.viewport.row_y(false, 2) >= 0.);
        assert_eq!(s.reading.bounds[0].get(), pane);
    });
}

#[gpui::test]
fn workbench_sticky_tracks_pan_and_wrap_of_long_signatures(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let source = format!(
        "package p\nfunc Long({}last int) {{\n{}}}\n",
        (0..80)
            .map(|i| format!("参数{i} int, "))
            .collect::<String>(),
        "    call()\n".repeat(100)
    );
    std::fs::write(repo.path().join("a.go"), &source).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && !s.drawers.outline.is_empty()
    });
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let scroll = |win: &mut VisualTestContext, dx, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    scroll(win, 0., -440.);
    scroll(win, -160., 0.);
    let code = win.debug_bounds("sticky-ink-1").unwrap();
    assert_eq!(code.left(), pane.left() - px(160.));
    scroll(win, 0., 5000.);
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    scroll(win, 0., -460.);
    let first = win.debug_bounds("sticky-ink-1").unwrap();
    let slot = win.debug_bounds("sticky-0").unwrap();
    assert_eq!(first.left(), pane.left());
    assert!(first.size.width > pane.size.width / 2. && first.size.width <= pane.size.width);
    win.update(|_, cx| {
        let s = view.read(cx);
        let input = s.reader.read(cx);
        assert!(input.code_row_starts()[2] > 2);
        assert_eq!(slot.size.height, input.code_viewport().1);
        assert_eq!(input.value().as_ref(), source);
    });
    click(win, "sticky-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 1);
        assert!(s.viewport.row_y(false, 1) >= 0.);
    });
}

#[gpui::test]
fn workbench_tree_reopen_discovers_cli_and_disables_occupied_local_branch(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("cli");
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 1);
    click(win, "close-worktrees");
    git(
        &root,
        &[
            "worktree",
            "add",
            "-b",
            "cli-topic",
            path.to_str().unwrap(),
            "base",
        ],
    );
    std::fs::write(path.join("pending"), "keep").unwrap();
    click(win, "branch-picker");
    let branch_card = win.debug_bounds("branch-card").unwrap();
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 2);
    let tree_card = win.debug_bounds("tree-card").unwrap();
    assert!(win.debug_bounds("tree-relation-0").is_none());
    assert!(win.debug_bounds("tree-relation-1").is_some());
    assert_eq!(tree_card.right(), branch_card.right());
    assert_eq!(tree_card.top(), branch_card.top());
    win.update(|_, cx| {
        let t = &view.read(cx).worktrees[1];
        assert_eq!(
            t.relation,
            alula_core::WorktreeRelation::Merged("main".into())
        );
        assert_eq!(t.changes, Some(1));
    });
    click(win, "add-tree");
    click(win, "tree-existing");
    let form = win.debug_bounds("tree-card").unwrap();
    click(win, "tree-branch");
    win.simulate_input("cli-topic");
    win.run_until_parked();
    assert_eq!(form, win.debug_bounds("tree-card").unwrap());
    assert!(win.debug_bounds("tree-occupied-0").is_some());
    assert!(
        win.debug_bounds("tree-ref-0").unwrap().top()
            >= win.debug_bounds("tree-branch").unwrap().bottom()
    );
    win.simulate_keystrokes("enter escape");
    win.update(|_, cx| assert!(view.read(cx).tree_form.is_some()));
    click(win, "create-tree");
    win.update(|_, cx| {
        assert!(
            view.read(cx)
                .tree_error
                .as_ref()
                .is_some_and(|s| s.contains("检出"))
        )
    });
    assert!(path.join("pending").exists());
}

#[gpui::test]
fn workbench_tree_picker_dismisses_on_outside_click_without_stealing_focus(
    cx: &mut TestAppContext,
) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 1);
    click(win, "add-tree");
    let state = |win: &mut VisualTestContext| {
        win.update(|_, cx| view.read(cx).tree_form.as_ref().unwrap().ref_state(cx))
    };
    let blank = |win: &mut VisualTestContext| {
        let card = win.debug_bounds("tree-card").unwrap();
        win.simulate_click(
            point(card.left() + px(8.), card.center().y),
            Modifiers::default(),
        );
        win.run_until_parked();
    };

    click(win, "tree-base");
    click(win, "tree-base");
    assert_eq!(state(win), ("HEAD".into(), true));
    blank(win);
    assert_eq!(state(win), ("HEAD".into(), false));
    click(win, "tree-arrow");
    assert!(win.debug_bounds("tree-target").is_some());
    click(win, "tree-path");
    assert_eq!(state(win), ("HEAD".into(), false));
    win.simulate_keystrokes("cmd-a backspace");
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).tree_form.as_ref().unwrap().target_text(cx),
            ""
        )
    });

    click(win, "tree-base");
    click(win, "tree-existing");
    assert_eq!(state(win), (String::new(), false));
    click(win, "tree-branch");
    click(win, "tree-ref-0");
    assert_eq!(state(win), ("base".into(), false));
    click(win, "tree-branch");
    assert!(state(win).1);
    blank(win);
    assert_eq!(state(win), ("base".into(), false));
}

#[gpui::test]
fn workbench_tree_direct_typing_and_async_ref_selection(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    for branch in ["topic-1", "topic-2"] {
        git(&root, &["branch", branch]);
    }
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "branch-picker");
    click(win, "branch-action-6");
    poll_until(&view, win, |s| s.worktrees.len() == 1);
    click(win, "add-tree");
    let state = |win: &mut VisualTestContext| {
        win.update(|_, cx| view.read(cx).tree_form.as_ref().unwrap().ref_state(cx))
    };
    win.simulate_keystrokes("tab tab");
    win.simulate_input("head");
    win.run_until_parked();
    assert_eq!(state(win), ("head".into(), true));
    win.simulate_keystrokes("down enter");
    assert_eq!(state(win), ("HEAD".into(), false));
    click(win, "tree-base");
    assert!(state(win).1);
    click(win, "tree-arrow");
    assert!(!state(win).1);
    click(win, "tree-arrow");
    win.simulate_input("refs/heads/bas");
    win.simulate_keystrokes("enter");
    assert_eq!(state(win), ("refs/heads/base".into(), false));
    win.simulate_keystrokes("cmd-a");
    let sha = String::from_utf8(git(&root, &["rev-parse", "HEAD"])).unwrap();
    win.simulate_input(sha.trim());
    win.simulate_keystrokes("escape");
    assert_eq!(state(win), (sha.trim().to_owned(), false));
    click(win, "tree-existing");
    win.simulate_input("topic");
    win.run_until_parked();
    assert_eq!(state(win), ("topic".into(), true));
    win.simulate_keystrokes("down");
    // A new ref changes the order while the dropdown is open.
    git(&root, &["branch", "topic-0"]);
    let reload = |win: &mut VisualTestContext| {
        win.update(|_, cx| view.update(cx, |s, _| s.reload_worktrees()));
        poll_until(&view, win, |s| !s.worktrees.is_empty());
    };
    reload(win);
    win.simulate_keystrokes("enter");
    assert_eq!(state(win), ("topic-2".into(), false));
    click(win, "tree-branch");
    git(&root, &["branch", "-d", "topic-2"]);
    reload(win);
    win.simulate_keystrokes("enter");
    assert_eq!(state(win), ("base".into(), false));
}
