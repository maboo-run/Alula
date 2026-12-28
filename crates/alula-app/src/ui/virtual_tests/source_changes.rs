use super::compare::{git, repository};
use super::*;
use std::{fs, time::Duration};

#[gpui::test]
fn source_change_rollback_is_one_undo_step_and_preserves_the_index(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("a.txt");
    let base = "开头🦀\n原始\n分隔\n结尾\n删掉\n";
    fs::write(&file, base).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "baseline"]);
    fs::write(&file, base.replace("原始", "暂存")).unwrap();
    git(&root, &["add", "a.txt"]);
    let disk = "开头🦀\n改写\n分隔\n新增\n结尾\n";
    fs::write(&file, disk).unwrap();
    let index = git(&root, &["show", ":a.txt"]);
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| !s.source_changes.diff.markers.is_empty());
    click(win, "change-row-1");
    click(win, "change-next");
    click(win, "change-previous");
    click(win, "change-rollback");
    poll_until(&view, win, |s| s.tools.modified);
    let check = |win: &mut gpui::VisualTestContext, text: &str| {
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.reader.read(cx).value().as_ref(), text);
            assert_eq!(s.tools.modified, text != disk);
            assert!(s.tools.editing);
        });
    };
    check(win, &disk.replace("改写", "原始"));
    win.simulate_keystrokes("cmd-z");
    check(win, disk);
    win.simulate_keystrokes("cmd-shift-z");
    check(win, &disk.replace("改写", "原始"));
    win.executor().advance_clock(Duration::from_millis(300));
    win.run_until_parked();
    click(win, "change-row-3");
    click(win, "change-rollback");
    win.run_until_parked();
    check(win, "开头🦀\n原始\n分隔\n结尾\n");
    win.executor().advance_clock(Duration::from_millis(300));
    win.run_until_parked();
    click(win, "change-row-4");
    click(win, "change-rollback");
    win.run_until_parked();
    check(win, base);
    assert_eq!(fs::read_to_string(&file).unwrap(), disk);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.tools.saving && !s.tools.modified);
    assert_eq!(fs::read_to_string(&file).unwrap(), base);
    assert_eq!(git(&root, &["show", ":a.txt"]), index);
}

pub(super) fn painted_marks(
    win: &mut gpui::VisualTestContext,
) -> Vec<(alula_code::DiffKind, gpui::Bounds<gpui::Pixels>)> {
    use super::super::source_changes::PAINTED_CHANGE_MARKS;

    // Selectors can retain previous frames. Check only quads drawn now.
    PAINTED_CHANGE_MARKS.take();
    win.update(|w, _| w.refresh());
    win.run_until_parked();
    PAINTED_CHANGE_MARKS.take()
}

fn settle_diff(win: &mut gpui::VisualTestContext) {
    win.run_until_parked();
    win.executor().advance_clock(Duration::from_millis(300));
    win.run_until_parked();
}

#[gpui::test]
fn source_changes_follow_typing_navigation_scroll_and_reopen(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let original = String::from_utf8(git(&root, &["show", "HEAD:b.txt"])).unwrap();
    fs::write(root.join("b.txt"), &original).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_input("before ");
    win.simulate_input("第一次");
    win.simulate_keystrokes("cmd-l 1 7 5 enter");
    win.simulate_input("after ");
    settle_diff(win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.source_changes.diff.blocks.len(), 2);
        assert_eq!(s.source_changes.diff.block_at(174), Some(1));
        assert!(s.tools.modified);
    });
    let selected = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).source_changes.selected())
    };
    win.simulate_keystrokes("shift-f7");
    win.run_until_parked();
    assert_eq!(selected(win), Some(0));
    let first = win.debug_bounds("change-row-0").unwrap();
    let card = win.debug_bounds("source-change").unwrap();
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    assert!(first.size.width >= px(6.) && first.right() <= pane.left());
    assert!(
        card.top() >= first.bottom() && card.bottom() < pane.bottom(),
        "first={first:?} card={card:?} pane={pane:?}"
    );
    assert!(card.contains(&win.debug_bounds("change-rollback").unwrap().center()));
    win.simulate_keystrokes("f7");
    win.run_until_parked();
    assert_eq!(selected(win), Some(1));
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 174);
        assert!(s.viewport.first_visible() > 90);
    });
    let anchor = win.debug_bounds("change-row-174").unwrap();
    let card = win.debug_bounds("source-change").unwrap();
    assert!(
        card.bottom() <= anchor.top() || card.top() >= anchor.bottom(),
        "anchor={anchor:?} card={card:?} pane={pane:?}"
    );
    win.simulate_keystrokes("escape");
    assert_eq!(selected(win), None);
    click(win, "change-row-174");
    win.simulate_keystrokes("cmd-l");
    assert_eq!(selected(win), None);
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None));
    click(win, "change-row-174");
    assert_eq!(selected(win), Some(1));
    win.simulate_click(
        pane.top_right() + point(px(-85.), px(12.)),
        Modifiers::default(),
    );
    assert_eq!(selected(win), None);
    click(win, "change-row-174");
    win.simulate_event(ScrollWheelEvent {
        position: pane.top_right() + point(px(-80.), px(60.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(180.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    assert_eq!(selected(win), None);
    win.simulate_keystrokes("shift-f7");
    assert!(selected(win).is_some());
    click(win, "change-close");
    assert_eq!(selected(win), None);
    win.simulate_keystrokes("f7");
    click(win, "change-rollback");
    settle_diff(win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.source_changes.diff.blocks.len(), 1);
        assert_eq!(
            s.reader.read(cx).value().as_ref(),
            format!("before 第一次{original}")
        );
    });
    win.simulate_keystrokes("f7");
    click(win, "change-rollback");
    settle_diff(win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.modified && s.source_changes.diff.blocks.is_empty());
        assert_eq!(s.reader.read(cx).value().as_ref(), original);
    });
    win.simulate_keystrokes("cmd-w");
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    assert_eq!(selected(win), None);
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn source_changes_handle_new_files_parked_drafts_and_external_edits(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let file = repo.path().join("a.go");
    let original = fs::read_to_string(&file).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let new_file_marks = painted_marks(win);
    assert_eq!(new_file_marks.len(), 1);
    assert_eq!(new_file_marks[0].0, alula_code::DiffKind::Added);
    click(win, "change-row-0");
    click(win, "change-rollback");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.editing);
        assert_eq!(s.reader.read(cx).value().as_ref(), original);
    });
    click(win, "source-lock");
    win.simulate_input("// note");
    win.simulate_keystrokes("enter");
    settle_diff(win);
    click(win, "change-row-0");
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.selected(), None));
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.tools.modified && !s.source_changes.diff.blocks.is_empty()
    });
    click(win, "change-row-0");
    click(win, "change-rollback");
    settle_diff(win);
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), original));
    win.simulate_keystrokes("cmd-z");
    settle_diff(win);
    let draft = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(draft.starts_with("// note"));
    click(win, "change-row-0");
    fs::write(&file, "external change\n").unwrap();
    click(win, "change-rollback");
    poll_until(&view, win, |s| s.tools.disk.has_notice());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).value(), draft);
        assert!(s.tools.modified && s.source_changes.selected().is_none());
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), "external change\n");
}

#[gpui::test]
fn source_changes_use_original_path_behind_a_rename_and_reveal_folded_rows(
    cx: &mut TestAppContext,
) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let original =
        "package demo\nfunc read() {\n    if ready {\n        run()\n    }\n}\nfunc more() {}\n";
    fs::write(root.join("before.go"), original).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "original"]);
    git(&root, &["mv", "before.go", "after.go"]);
    let file = root.join("after.go");
    let changed = original.replace("run()", &format!("run({})", "测试".repeat(150)));
    fs::write(&file, &changed).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.source_changes.diff.block_at(3).is_some() && s.folding.blocks.contains_key(&1)
    });
    let expanded = painted_marks(win);
    click(win, "fold-row-1");
    let folded = painted_marks(win);
    assert_eq!(folded.len(), 1);
    assert_ne!(folded[0].1.top(), expanded[0].1.top());
    win.simulate_keystrokes("alt-z f7");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.source_changes.selected(), Some(0));
        assert_eq!(s.reader.read(cx).cursor_position().line, 3);
        assert!(s.reader.read(cx).code_folds().is_empty());
    });
    let list = win.debug_bounds("change-preview").unwrap();
    let line = win.debug_bounds("change-line-1").unwrap();
    assert!(list.top() >= win.debug_bounds("change-row-3").unwrap().bottom());
    win.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(-100.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(win.debug_bounds("change-line-1").unwrap().left() < line.left());
    win.update(|_, cx| assert_eq!(view.read(cx).viewport.x[0].get(), 0.));
    win.simulate_keystrokes("escape");
    let rect = win.debug_bounds("change-row-3").unwrap();
    assert!(rect.size.height > px(50.));
    win.simulate_click(
        rect.bottom_left() + point(px(3.), px(-5.)),
        Modifiers::default(),
    );
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.selected(), Some(0)));
    win.simulate_keystrokes("escape");
    let at = rect.top_right() + point(px(90.), px(8.));
    win.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    win.run_until_parked();
    click(win, "menu-source-change");
    click(win, "change-rollback");
    poll_until(&view, win, |s| s.tools.modified);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.selected.as_deref(),
            Some(std::path::Path::new("after.go"))
        );
        assert_eq!(s.reader.read(cx).value().as_ref(), original);
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(fs::read_to_string(&file).unwrap(), changed);
}

#[gpui::test]
fn source_changes_empty_file_previews_the_entire_deleted_block(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let original = String::from_utf8(git(&root, &["show", "HEAD:b.txt"])).unwrap();
    let file = root.join("b.txt");
    fs::write(&file, "").unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| s.source_changes.diff.block_at(0).is_some());
    let empty_marks = painted_marks(win);
    assert_eq!(empty_marks.len(), 1);
    assert_eq!(empty_marks[0].0, alula_code::DiffKind::Removed);
    let mark = empty_marks[0].1.center();
    win.simulate_mouse_move(mark, None, Modifiers::default());
    win.run_until_parked();
    let card = win.debug_bounds("change-mark-preview").unwrap();
    assert!(card.size.height < px(110.) && card.right() < mark.x);
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.hovered_mark(), None));
    win.simulate_click(mark, Modifiers::default());
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), 0));
    click(win, "change-row-0");
    let list = win.debug_bounds("change-preview").unwrap();
    assert!(list.size.height < px(240.));
    win.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-6000.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(list.contains(&win.debug_bounds("change-line-200").unwrap().center()));
    click(win, "change-rollback");
    poll_until(&view, win, |s| s.tools.modified);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).value().as_ref(), original);
        assert_eq!(s.reader.read(cx).cursor_position().line, 0);
    });
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().is_empty()));
    assert_eq!(fs::read(&file).unwrap(), Vec::<u8>::new());
}

#[gpui::test]
fn source_changes_reject_a_stale_head_and_keep_the_current_draft(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    let disk = fs::read_to_string(&file).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| s.source_changes.diff.block_at(0).is_some());
    click(win, "source-lock");
    win.simulate_input("draft ");
    settle_diff(win);
    click(win, "change-row-0");
    git(&root, &["commit", "-qam", "new baseline"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    click(win, "change-rollback");
    poll_until(&view, win, |s| {
        s.source_changes.selected().is_none()
            && s.snapshot.as_ref().is_some_and(|s| s.changes.is_empty())
            && s.source_changes.diff.block_at(0).is_some()
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).value().as_ref(), format!("draft {disk}"));
        assert!(s.tools.modified);
    });
    click(win, "change-row-0");
    click(win, "change-rollback");
    poll_until(&view, win, |s| !s.tools.modified);
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), disk));
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn source_changes_in_a_plain_folder_preserve_crlf_and_discard_obsolete_edits(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("work.txt");
    let original = "第一行🦀\r\nsecond\r\n结尾";
    fs::write(&file, original).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.plain_folder);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-l 2 enter");
    win.simulate_input("改动");
    settle_diff(win);
    click(win, "change-row-1");
    click(win, "change-rollback");
    settle_diff(win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.modified && s.source_changes.diff.blocks.is_empty());
        assert_eq!(s.reader.read(cx).value().as_ref(), original);
    });
    win.simulate_keystrokes("cmd-z");
    settle_diff(win);
    click(win, "change-row-1");
    click(win, "source-lock");
    answer_dialog(win, "放弃修改");
    settle_diff(win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.modified && !s.tools.editing);
        assert!(s.source_changes.selected().is_none() && s.source_changes.diff.blocks.is_empty());
        assert_eq!(s.reader.read(cx).value().as_ref(), original);
    });
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[gpui::test]
fn tabs_distinguish_added_modified_and_unsaved_across_files(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let original = git(&root, &["show", "HEAD:b.txt"]);
    fs::write(root.join("b.txt"), &original).unwrap();
    fs::write(root.join("c.txt"), "new\n").unwrap();
    let (view, win) = workspace(cx);
    let state = |win: &mut gpui::VisualTestContext, path: &str| {
        win.update(|_, cx| view.read(cx).tab_state(std::path::Path::new(path)))
    };
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    assert_eq!(state(win, "b.txt"), (false, None));
    click(win, "source-lock");
    win.run_until_parked();
    let clean = win.debug_bounds("tab-container-0").unwrap();
    win.simulate_input("draft ");
    win.run_until_parked();
    let title = win.debug_bounds("tab-title-0-b.txt").unwrap();
    assert_eq!(state(win, "b.txt"), (true, Some('M')));
    let gap = win.debug_bounds("dirty-tab-0").unwrap().left() - title.right();
    assert!(
        (px(0.)..=px(6.)).contains(&gap),
        "title to save button: {gap:?}"
    );
    assert!(win.debug_bounds("tab-status-0-修改").is_none());
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    assert_eq!(state(win, "b.txt"), (false, None));
    assert_eq!(win.debug_bounds("tab-container-0"), Some(clean));
    win.simulate_keystrokes("cmd-shift-z");
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded && s.content == "new\n");
    assert_eq!(state(win, "b.txt"), (true, Some('M')));
    assert_eq!(state(win, "c.txt"), (false, Some('?')));
    assert!(win.debug_bounds("tab-status-1-新增").is_none());
    click(win, "source-lock");
    win.simulate_input("more ");
    win.run_until_parked();
    let added = win.debug_bounds("tab-title-1-c.txt").unwrap();
    assert_eq!(state(win, "c.txt"), (true, Some('?')));
    assert_eq!(
        win.debug_bounds("dirty-tab-1").unwrap().left() - added.right(),
        gap
    );
    click(win, "open-file-list");
    win.run_until_parked();
    for (item, title, status) in [
        (
            "file-list-item-0",
            "file-list-title-0",
            "file-list-status-0-修改",
        ),
        (
            "file-list-item-1",
            "file-list-title-1",
            "file-list-status-1-新增",
        ),
    ] {
        let row = win.debug_bounds(item).unwrap();
        assert!(row.contains(&win.debug_bounds(title).unwrap().center()));
        assert!(win.debug_bounds(status).is_none());
    }
    win.simulate_keystrokes("escape");
    win.run_until_parked();
    click(win, "dirty-tab-0");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().is_some_and(|s| s.changes.len() == 2)
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified && s.tools.drafts.is_empty());
        assert_eq!(s.selected.as_deref(), Some(std::path::Path::new("c.txt")));
    });
    assert_eq!(state(win, "b.txt"), (false, Some('M')));
    assert_eq!(state(win, "c.txt"), (true, Some('?')));
    assert_eq!(win.debug_bounds("tab-container-0"), Some(clean));
    assert!(
        fs::read_to_string(root.join("b.txt"))
            .unwrap()
            .starts_with("draft ")
    );
    assert_eq!(fs::read_to_string(root.join("c.txt")).unwrap(), "new\n");
    git(&root, &["add", "c.txt"]);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| {
        !s.tools.modified
            && !s.busy
            && s.snapshot.as_ref().is_some_and(|s| {
                s.changes
                    .iter()
                    .any(|c| c.index == 'A' && c.worktree == 'M')
            })
    });
    assert_eq!(state(win, "c.txt"), (false, Some('A')));
    assert_eq!(state(win, "b.txt"), (false, Some('M')));
    let new_width = win.debug_bounds("tab-container-1").unwrap().size.width;
    assert_eq!(git(&root, &["show", ":c.txt"]), b"new\n");
    click(win, "open-file-list");
    win.run_until_parked();
    click(win, "file-list-title-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.starts_with("draft ")
    });
    let new_title = win.debug_bounds("tab-title-1-c.txt").unwrap();
    win.simulate_mouse_move(new_title.center(), None, Modifiers::default());
    win.executor().advance_clock(Duration::from_millis(850));
    win.run_until_parked();
    win.update(|w, _| assert!(w.has_visible_tooltip()));
    click(win, "tab-title-1-c.txt");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.starts_with("more ")
    });
    git(&root, &["commit", "-qam", "save edits"]);
    click(win, "refresh");
    poll_until(&view, win, |s| {
        !s.busy && s.snapshot.as_ref().is_some_and(|s| s.changes.is_empty())
    });
    assert_eq!(win.debug_bounds("tab-container-0"), Some(clean));
    assert_eq!(
        win.debug_bounds("tab-container-1").unwrap().size.width,
        new_width
    );
    assert_eq!(state(win, "b.txt"), (false, None));
    assert_eq!(state(win, "c.txt"), (false, None));
    assert!(git(&root, &["status", "--porcelain"]).is_empty());
}

#[gpui::test]
fn source_changes_emphasize_words_on_both_sides_and_after_navigation(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("a.txt");
    let old = "\t描述: \"旧名称\", enabled: false,\n\tlimit: 12,\nkeep\nlast\n";
    let current = "\t描述: \"新名称\", enabled: true,\n\tlimit: 25,\nkeep\nlast";
    fs::write(&file, old).unwrap();
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-qm", "preview baseline"]);
    fs::write(&file, current).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.source_changes.diff.blocks.len() == 2);
    click(win, "change-row-1");
    let check = |win: &mut gpui::VisualTestContext| {
        let card = win.debug_bounds("change-preview").unwrap();
        for id in [
            "change-words-0",
            "change-words-1",
            "change-words-2",
            "change-words-3",
        ] {
            let bounds = win
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(card.contains(&bounds.center()));
        }
    };
    check(win);
    click(win, "change-next");
    for id in ["change-ending-0", "change-ending-1"] {
        assert!(win.debug_bounds(id).is_some(), "{id}");
    }
    win.simulate_keystrokes("shift-f7");
    win.run_until_parked();
    check(win);
    win.simulate_keystrokes("escape");
    click(win, "change-row-0");
    check(win);
    click(win, "change-close");
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert_eq!(git(&root, &["show", ":a.txt"]), old.as_bytes());
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn source_change_marks_follow_the_whole_document_and_coexist_with_search(cx: &mut TestAppContext) {
    use alula_code::DiffKind::{Added, Modified, Removed};

    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("a.txt");
    let base = "needle\n".to_owned()
        + &(1..=200).map(|i| format!("line {i}\n")).collect::<String>()
        + "tail\n";
    let base = base.replace("line 10\n", &format!("{}\n", "宽行".repeat(450)));
    fs::write(&file, &base).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "baseline"]);
    let staged = base.replace("line 50\n", "needle changed\n");
    fs::write(&file, &staged).unwrap();
    git(&root, &["add", "a.txt"]);
    let disk = staged
        .replace("line 100\n", "replacement\nneedle added\nextra\n")
        .replace("tail\n", "");
    fs::write(&file, &disk).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    let open = |win: &mut gpui::VisualTestContext| {
        click(win, "file-0");
        poll_until(&view, win, |s| {
            s.content == disk && s.source_changes.diff.blocks.len() == 3
        });
    };
    let check_marks = |win: &mut gpui::VisualTestContext| {
        let marks = painted_marks(win);
        assert_eq!(
            marks.iter().map(|m| m.0).collect::<Vec<_>>(),
            [Modified, Modified, Added, Removed]
        );
        let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
        for ((_, mark), fraction) in marks.iter().zip([0.25, 0.5, 0.5, 1.]) {
            assert!(mark.size.width >= px(4.) && mark.size.height >= px(2.));
            assert!(mark.right() < pane.right() - px(16.) && mark.left() > pane.right() - px(24.));
            assert!(mark.top() >= pane.top() && mark.bottom() <= pane.bottom());
            assert!((mark.top() - pane.top() - pane.size.height * fraction).abs() < px(12.));
        }
        marks
    };
    open(win);
    let marks = check_marks(win);
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());

    // A single replacement can paint a blue span followed by a green one.
    let tail = marks[2].1.center();
    win.simulate_mouse_move(tail, None, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.hovered_mark(), Some(101)));
    assert!(win.debug_bounds("change-mark-new-needle added").is_some());
    assert!(win.debug_bounds("change-mark-old-line 100").is_none());
    win.simulate_click(tail, Modifiers::default());
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 101));
    win.simulate_keystrokes("alt-cmd-left");
    click(win, "source-lock");
    win.simulate_keystrokes("right");
    settle_diff(win);
    let words = win.debug_bounds("word-marks-3").unwrap();
    let with_words = check_marks(win);
    assert!(with_words.iter().all(|(_, b)| !b.intersects(&words)));
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("needle");
    win.run_until_parked();
    let find = win.debug_bounds("find-marks").unwrap();
    let with_find = check_marks(win);
    assert!(with_find.iter().all(|(_, b)| !b.intersects(&find)));
    win.simulate_keystrokes("escape");
    for amount in [-1100., 1100.] {
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(amount))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        assert_eq!(painted_marks(win), with_words);
        win.update(|_, cx| assert_eq!(view.read(cx).viewport.first_visible() > 10, amount < 0.));
    }
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    let wrapped = painted_marks(win);
    assert_eq!(wrapped.len(), 4);
    assert!(wrapped[0].1.top() > marks[0].1.top() + px(10.));
    win.simulate_keystrokes("alt-z cmd-l 4 enter");
    win.simulate_input("draft");
    settle_diff(win);
    let draft = painted_marks(win);
    assert_eq!(draft.len(), 5);
    assert_eq!(draft[0].0, Modified);
    assert!(draft[0].1.top() < marks[0].1.top());
    win.simulate_keystrokes("cmd-z");
    settle_diff(win);
    check_marks(win);
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded && s.content != disk);
    assert!(painted_marks(win).is_empty());
    open(win);
    check_marks(win);
    win.simulate_keystrokes("cmd-w");
    open(win);
    check_marks(win);
    assert_eq!(fs::read_to_string(&file).unwrap(), disk);
    assert_eq!(git(&root, &["show", ":a.txt"]), staged.as_bytes());
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn source_change_marks_pair_old_and_new_text_in_both_directions(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("a.txt");
    let lines = |label| {
        (0..400)
            .map(|i| format!("{label} {i}\r\n"))
            .collect::<String>()
    };
    fs::write(&file, lines("原文")).unwrap();
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-qm", "before"]);
    fs::write(&file, lines("新版本")).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| s.source_changes.diff.blocks.len() == 1);
    let mark = painted_marks(win)[0].1;
    for (part, old, new) in [
        (
            0.75,
            "change-mark-old-原文 301",
            "change-mark-new-新版本 301",
        ),
        (
            0.25,
            "change-mark-old-原文 101",
            "change-mark-new-新版本 101",
        ),
    ] {
        let at = point(mark.center().x, mark.top() + mark.size.height * part);
        win.simulate_mouse_move(at, None, Modifiers::default());
        win.run_until_parked();
        let card = win.debug_bounds("change-mark-preview").unwrap();
        let before = win.debug_bounds(old).unwrap();
        let after = win.debug_bounds(new).unwrap();
        assert!(before.bottom() <= after.top());
        assert!(card.contains(&before.center()) && card.contains(&after.center()));
    }
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.selected.as_deref() == Some(std::path::Path::new("b.txt"))
    });
    win.update(|_, cx| assert!(view.read(cx).source_changes.hovered_mark().is_none()));
}

#[gpui::test]
fn source_change_marks_long_addition_follows_the_pointer(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("a.txt");
    let text = (0..400).map(|i| format!("新行 {i}\n")).collect::<String>();
    fs::write(&file, &text).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content == text && s.source_changes.diff.blocks.len() == 1
    });
    let mark = painted_marks(win)[0].1;
    assert!(mark.size.height > px(300.));
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    for dx in [7., 12., 15.] {
        let track = point(pane.right() - px(dx), mark.center().y);
        win.simulate_mouse_move(track, None, Modifiers::default());
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).source_changes.hovered_mark(), None));
    }
    let hover = |win: &mut gpui::VisualTestContext, fraction: f32, sample| {
        let p = point(mark.center().x, mark.top() + mark.size.height * fraction);
        win.simulate_mouse_move(p, None, Modifiers::default());
        win.run_until_parked();
        let row = win.update(|_, cx| view.read(cx).source_changes.hovered_mark().unwrap());
        assert!(row.abs_diff((400. * fraction) as usize) <= 1);
        let card = win.debug_bounds("change-mark-preview").unwrap();
        let line = win.debug_bounds(sample).unwrap();
        assert!(card.contains(&line.center()) && card.right() < p.x);
        (p, row)
    };
    hover(win, 0.2, "change-mark-new-新行 81");
    let (p, _) = hover(win, 0.8, "change-mark-new-新行 321");
    win.simulate_event(ScrollWheelEvent {
        position: p,
        delta: ScrollDelta::Pixels(point(px(0.), px(-700.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.source_changes.hovered_mark(), None);
        assert!(s.viewport.first_visible() > 5);
    });
    let (p, row) = hover(win, 0.75, "change-mark-new-新行 301");
    win.simulate_click(p, Modifiers::default());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line as usize, row);
        assert_eq!(s.source_changes.hovered_mark(), None);
        assert!(!s.tools.modified);
    });
    assert_eq!(fs::read_to_string(file).unwrap(), text);
}

#[gpui::test]
fn source_change_marks_coalesce_dense_edits_per_pixel(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("b.txt");
    let lines = |value: &str| {
        (0..360)
            .map(|i| format!("keep {i}\n{value} {i}\n"))
            .collect::<String>()
    };
    fs::write(&file, lines("before")).unwrap();
    git(&root, &["commit", "-qam", "many lines"]);
    fs::write(&file, lines("after")).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.right_tabs = true;
            s.settings.hide_minimap = true;
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| !s.source_changes.diff.blocks.is_empty());
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.diff.blocks.len(), 360));
    for height in [320., 410.] {
        win.simulate_resize(size(px(1180.), px(height)));
        let marks = painted_marks(win);
        let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
        let tabs = win.debug_bounds("right-file-tabs").unwrap();
        // Adjacent same-colour quads form one solid strip. Hit testing still
        // resolves individual edits rather than jumping to the first one.
        assert_eq!(marks.len(), 1);
        assert!(marks[0].1.size.height >= pane.size.height - px(3.));
        assert!(pane.right() <= tabs.left());
        assert!(
            marks
                .iter()
                .all(|(_, mark)| mark.right() < pane.right() - px(16.)
                    && mark.left() > pane.right() - px(24.))
        );
        assert!(marks.last().unwrap().1.bottom() <= pane.bottom());
        let (builds, hits, frames) = scroll_sample(win, pane.center(), "dense");
        assert_eq!(builds, 0, "scroll must reuse the projected change marks");
        assert!(frames > 0);
        assert_eq!(
            hits, frames,
            "a continuous set of marks needs just one hitbox per frame"
        );
        assert_eq!(painted_marks(win), marks);
        let middle = marks[0].1.center();
        win.simulate_mouse_move(middle, None, Modifiers::default());
        win.run_until_parked();
        let row = win.update(|_, cx| view.read(cx).source_changes.hovered_mark().unwrap());
        assert!(row.abs_diff(360) < 10 && row % 2 == 1);
        win.simulate_click(middle, Modifiers::default());
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).cursor_position().line as usize,
                row
            )
        });
    }
}

// ALULA_SCROLL_SAMPLE adds a longer timing run. Only deterministic work
// counts are asserted, so test hosts need no timing or frame-rate budget.
fn scroll_sample(
    win: &mut gpui::VisualTestContext,
    at: gpui::Point<gpui::Pixels>,
    label: &str,
) -> (usize, usize, usize) {
    use super::super::source_changes::MARK_WORK;
    let wheel = |win: &mut gpui::VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    let sample = std::env::var_os("ALULA_SCROLL_SAMPLE").is_some();
    let iterations = if sample { 64 } else { 8 };
    let mut times = Vec::with_capacity(iterations);
    MARK_WORK.take();
    for i in 0..iterations {
        let start = std::time::Instant::now();
        wheel(win, if i % 8 < 4 { -89. } else { 89. });
        times.push(start.elapsed().as_micros());
    }
    let (builds, hits, frames) = MARK_WORK.take();
    if sample {
        times.sort_unstable();
        eprintln!(
            "scroll {label} n={iterations} median_us={} p95_us={} projections={builds} hitboxes={hits} frames={frames}",
            times[iterations / 2],
            times[iterations * 95 / 100]
        );
    }
    (builds, hits, frames)
}

#[gpui::test]
fn source_scroll_frame_sample(cx: &mut TestAppContext) {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let lines = |word: &str| {
        (0..360)
            .map(|i| format!("keep {i}\n{word} {i}\n"))
            .collect::<String>()
    };
    fs::write(root.join("a.txt"), lines("before")).unwrap();
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-qm", "baseline"]);
    fs::write(root.join("a.txt"), lines("after")).unwrap();
    fs::write(root.join("b.txt"), "line of data\n".repeat(90000)).unwrap();
    fs::write(
        root.join("c.rs"),
        (0..1000)
            .map(|i| format!("fn sample_{i}(value: i32) -> i32 {{ value * 2 + {i} }}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.hide_minimap = true;
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    for (file, label) in [
        ("file-0", "dense"),
        ("file-1", "deep"),
        ("file-2", "syntax"),
    ] {
        click(win, file);
        poll_until(&view, win, |s| {
            s.content_loaded && !s.source_changes.diff.blocks.is_empty()
        });
        let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
        if label == "deep" {
            win.simulate_keystrokes("cmd-l 8 0 0 0 0 enter");
            win.run_until_parked();
            win.update(|_, cx| assert!(view.read(cx).viewport.first_visible() > 79000));
        }
        let cursor = win.update(|_, cx| view.read(cx).reader.read(cx).cursor());
        let (builds, hits, frames) = scroll_sample(win, pane.center(), label);
        assert_eq!(builds, 0, "{label}");
        assert!(
            frames > 0 && hits <= frames * 2,
            "{label}: {hits} hits over {frames} frames"
        );
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), cursor));
    }
}

#[gpui::test]
fn source_change_marks_hover_preview_and_click_to_navigate(cx: &mut TestAppContext) {
    use alula_code::DiffKind::{Added, Modified, Removed};

    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let file = root.join("a.go");
    let base = "package demo\nfunc run() {\noldCall()\n}\n".to_owned()
        + &(0..200)
            .map(|i| format!("// item {i}\n"))
            .collect::<String>()
        + "// deleted\n// end\n";
    fs::write(&file, &base).unwrap();
    git(&root, &["add", "a.go"]);
    git(&root, &["commit", "-qm", "before edits"]);
    let disk = base
        .replace("oldCall()", "newCall()")
        .replace("// item 64\n", "// updated\n")
        .replace("// item 145\n", "// inserted\n// item 145\n")
        .replace("// deleted\n", "");
    fs::write(&file, &disk).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| !s.busy && s.snapshot.is_some());
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.source_changes.diff.blocks.len() == 4 && s.folding.blocks.contains_key(&1)
    });
    let marks = painted_marks(win);
    assert_eq!(
        marks.iter().map(|m| m.0).collect::<Vec<_>>(),
        [Modified, Modified, Added, Removed]
    );
    let hover = |win: &mut gpui::VisualTestContext, position| {
        win.simulate_mouse_move(position, None, Modifiers::default());
        win.run_until_parked();
    };
    let preview = |win: &mut gpui::VisualTestContext, lines: &[&'static str]| {
        let card = win
            .debug_bounds("change-mark-preview")
            .expect("missing change preview");
        let size = win.update(|w, _| w.viewport_size());
        assert!(card.left() >= px(0.) && card.right() <= size.width);
        assert!(card.top() >= px(0.) && card.bottom() <= size.height);
        for &id in lines {
            let text = win
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(text.size.width > px(0.) && card.contains(&text.center()));
        }
    };
    // GPUI can retain selector bounds after a card closes. Check its active
    // target as well as the text laid out inside it.
    let hovered = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).source_changes.hovered_mark())
    };
    let check_jump = |win: &mut gpui::VisualTestContext, row: usize| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.content, disk);
            assert_eq!(s.reader.read(cx).cursor_position().line as usize, row);
            let top = px(s.viewport.row_y(false, row));
            assert!(top >= px(0.) && top < s.reading.bounds[0].get().size.height);
            assert_eq!(s.source_changes.hovered_mark(), None);
            assert_eq!(s.source_changes.selected(), None);
        });
    };
    let row = |text: &str| disk.lines().position(|line| line == text).unwrap();
    let changed = marks[1].1.center();
    let added = marks[2].1.center();
    let deleted = marks[3].1.center();
    let gap = point(changed.x, (changed.y + added.y) / 2.);
    hover(win, changed);
    preview(
        win,
        &["change-mark-old-// item 64", "change-mark-new-// updated"],
    );
    assert_eq!(hovered(win), Some(row("// updated")));
    hover(win, added);
    preview(win, &["change-mark-new-// inserted"]);
    assert!(win.debug_bounds("change-mark-old-").is_none());
    assert_eq!(hovered(win), Some(row("// inserted")));
    hover(win, deleted);
    preview(win, &["change-mark-old-// deleted"]);
    assert!(win.debug_bounds("change-mark-new-").is_none());
    assert_eq!(hovered(win), Some(row("// end")));
    hover(win, gap);
    check_jump(win, 0);
    win.simulate_click(gap, Modifiers::default());
    win.run_until_parked();
    assert_eq!(hovered(win), None);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.source_changes.selected().is_none());
        assert!((s.reader.read(cx).cursor_position().line as usize) < row("// updated"));
    });

    // Scrolling moves the text but does not retarget the ruler.
    win.simulate_keystrokes("cmd-l 1 enter");
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    win.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-900.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).viewport.first_visible() > 10));
    assert_eq!(painted_marks(win), marks);
    hover(win, changed);
    assert_eq!(hovered(win), Some(row("// updated")));
    win.simulate_click(changed, Modifiers::default());
    check_jump(win, row("// updated"));
    click(win, "navigate-back");
    check_jump(win, 0);
    win.simulate_keystrokes("alt-cmd-right");
    check_jump(win, row("// updated"));
    hover(win, deleted);
    win.simulate_click(deleted, Modifiers::default());
    check_jump(win, row("// end"));
    win.simulate_keystrokes("alt-cmd-left");
    check_jump(win, row("// updated"));
    win.simulate_keystrokes("alt-cmd-left");
    check_jump(win, 0);

    // A hidden line uses its folded position for hit testing, then opens the
    // fold so the destination is visible. The left gutter keeps its own card.
    click(win, "fold-row-1");
    win.update(|_, cx| assert!(!view.read(cx).reader.read(cx).code_folds().is_empty()));
    let folded = painted_marks(win)[0].1.center();
    hover(win, folded);
    preview(
        win,
        &["change-mark-old-oldCall()", "change-mark-new-newCall()"],
    );
    assert_eq!(hovered(win), Some(row("newCall()")));
    win.simulate_click(folded, Modifiers::default());
    check_jump(win, row("newCall()"));
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).code_folds().is_empty()));
    click(win, "change-row-2");
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.selected(), Some(0)));
    hover(win, changed);
    win.update(|_, cx| {
        let changes = &view.read(cx).source_changes;
        assert!(changes.selected().is_none() || changes.hovered_mark().is_none());
    });
    win.simulate_keystrokes("escape");
    assert_eq!(fs::read_to_string(file).unwrap(), disk);
    assert_eq!(git(&root, &["show", ":a.go"]), base.as_bytes());
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}
