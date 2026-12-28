use super::*;
use std::{fs, time::Duration};

#[gpui::test]
fn compare_then_reload_uses_disk_and_keeps_both_sides_unmodified(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let file = repo.path().join("a.go");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-e");
    cx.simulate_input("// my draft\n");
    let disk = "// another editor\npackage demo\n";
    fs::write(&file, disk).unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    click(cx, "disk-compare");
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        let rows = s.tools.review.as_ref().unwrap().compared().unwrap();
        assert_eq!(
            rows.iter().find_map(|r| r.old.as_ref()).unwrap().text,
            "// another editor"
        );
        assert_eq!(
            rows.iter().find_map(|r| r.new.as_ref()).unwrap().text,
            "// my draft"
        );
        assert!(s.tools.modified);
    });
    cx.simulate_keystrokes("escape");
    click(cx, "disk-reload");
    answer_dialog(cx, "取消");
    assert_eq!(fs::read_to_string(&file).unwrap(), disk);
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .starts_with("// my draft")
        )
    });
    click(cx, "disk-reload");
    answer_dialog(cx, "重新加载");
    poll_until(&view, cx, |s| {
        s.content == disk && !s.tools.modified && s.tools.editing
    });
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), disk));
    cx.simulate_input("after");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert!(fs::read_to_string(&file).unwrap().contains("after"));
}

#[gpui::test]
fn close_save_conflict_and_overwrite_check_the_confirmed_version(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let file = repo.path().join("a.go");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("draft");
    let expected = cx.update(|_, cx| view.read(cx).reader.read(cx).value().to_string());
    fs::write(&file, "disk 1").unwrap();
    cx.simulate_keystrokes("cmd-w");
    answer_dialog(cx, "保存");
    poll_until(&view, cx, |s| !s.busy && s.status.contains("保存失败"));
    click(cx, "disk-overwrite");
    cx.simulate_keystrokes("escape");
    assert_eq!(fs::read_to_string(&file).unwrap(), "disk 1");
    click(cx, "disk-overwrite");
    fs::write(&file, "disk 2").unwrap();
    answer_dialog(cx, "覆盖保存");
    poll_until(&view, cx, |s| !s.busy && s.status.contains("保存失败"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "disk 2");
    cx.update(|_, cx| assert!(view.read(cx).tools.modified));
    click(cx, "disk-overwrite");
    answer_dialog(cx, "覆盖保存");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    cx.simulate_keystrokes("cmd-w");
    assert!(!has_dialog(cx));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content == expected && !s.tools.modified);
}

#[gpui::test]
fn failed_batch_close_opens_conflicting_tab_without_losing_other_drafts(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let a = repo.path().join("a.go");
    let b = repo.path().join("b.go");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("// changed A\n");
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    click(cx, "source-lock");
    cx.simulate_input("// changed B\n");
    fs::write(&a, "first").unwrap();
    let point = cx.debug_bounds("tab-container-0").unwrap().center();
    cx.simulate_mouse_down(point, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(point, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("up enter");
    answer_dialog(cx, "保存");
    poll_until(&view, cx, |s| {
        !s.busy && s.tools.modified && s.content.contains("func run")
    });
    cx.run_until_parked();
    click(cx, "disk-reload");
    fs::write(&a, "second").unwrap();
    answer_dialog(cx, "重新加载");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.tabs.paths().len(), 2);
        assert!(s.tools.modified && s.reader.read(cx).value().contains("changed A"));
    });
    click(cx, "disk-reload");
    answer_dialog(cx, "重新加载");
    poll_until(&view, cx, |s| s.content == "second" && !s.tools.modified);
    click(cx, "tab-container-1");
    poll_until(&view, cx, |s| {
        s.content.contains("func makeReport") && s.tools.modified
    });
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().contains("changed B")));
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(fs::read_to_string(a).unwrap(), "second");
    assert!(fs::read_to_string(b).unwrap().contains("changed B"));
}

#[gpui::test]
fn missing_or_binary_disk_keeps_draft_and_allows_rechecking(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let file = repo.path().join("a.go");
    let moved = repo.path().join("moved.go");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("unsaved");
    fs::rename(&file, &moved).unwrap();
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && s.status.contains("保存失败"));
    assert!(!file.exists());
    fs::write(&file, b"\x00not text").unwrap();
    click(cx, "disk-retry");
    cx.run_until_parked();
    assert!(cx.debug_bounds("disk-overwrite").is_none());
    assert_eq!(fs::read(&file).unwrap(), b"\x00not text");
    fs::write(&file, "new").unwrap();
    click(cx, "disk-retry");
    cx.run_until_parked();
    click(cx, "disk-compare");
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().starts_with("unsaved")));
    assert_eq!(fs::read_to_string(file).unwrap(), "new");
}

#[gpui::test]
fn locking_after_discard_uses_current_disk_instead_of_old_baseline(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let file = repo.path().join("a.go");
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("my draft");
    fs::write(&file, "first change").unwrap();
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && s.status.contains("保存失败"));
    fs::write(&file, "second change").unwrap();
    click(cx, "disk-compare");
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    cx.update(|_, cx| {
        let rows = view
            .read(cx)
            .tools
            .review
            .as_ref()
            .unwrap()
            .compared()
            .unwrap();
        assert_eq!(rows[0].old.as_ref().unwrap().text, "second change");
    });
    cx.simulate_keystrokes("escape");
    click(cx, "source-lock");
    answer_dialog(cx, "放弃修改");
    poll_until(&view, cx, |s| s.content_loaded && !s.tools.editing);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.content, "second change");
        assert_eq!(s.reader.read(cx).value().as_str(), "second change");
    });
}
