use super::*;

fn switch_notice(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    warning: bool,
    parts: &[&str],
) {
    win.run_until_parked();
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.feedback_toast(w, cx).is_some(), "{}", s.status);
        let (_, message, alert) = s.toast.as_ref().unwrap();
        assert_eq!(*alert, warning, "{message}");
        assert!(parts.iter().all(|p| message.contains(*p)), "{message}");
    });
    assert!(win.debug_bounds("feedback-toast").unwrap().size.width > px(100.));
}

#[gpui::test]
fn switch_notice_preserves_markdown_during_save_and_reports_a_parked_draft(
    cx: &mut TestAppContext,
) {
    let (view, win, repo) = super::markdown_editing::note(cx, "# 原文");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.simulate_input("草稿");
    click(win, "file-2");
    win.update(|_, cx| assert!(view.read(cx).toast.is_none()));
    // Hold the write in flight so the file click cannot race a real filesystem write.
    win.update(|_, cx| view.update(cx, |s, _| s.tools.saving = true));
    click(win, "file-0");
    switch_notice(&view, win, true, &["正在保存", "稍后"]);
    win.simulate_keystrokes("cmd-p");
    win.simulate_input("b.go");
    win.simulate_keystrokes("enter");
    switch_notice(&view, win, true, &["正在保存", "稍后"]);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            assert!(s.overlay == Overlay::None);
            assert!(s.tools.modified && s.tools.drafts.is_empty());
            assert_eq!(s.reader.read(cx).value().as_str(), "# 原文草稿");
            s.tools.saving = false;
        })
    });
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.tools.drafts.len() == 1
    });
    switch_notice(&view, win, false, &["writing.md", "草稿", "未保存"]);
    click(win, "tab-container-0");
    poll_until(&view, win, |s| {
        s.tools.modified && s.tools.drafts.is_empty()
    });
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "# 原文草稿"));
    win.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    win.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
    win.update(|w, cx| assert!(view.read(cx).feedback_toast(w, cx).is_none()));
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        "# 原文"
    );
}

#[gpui::test]
fn switch_notice_covers_project_tabs_picker_close_and_background_drafts(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let first = test_repo(&view, win);
    let second = test_repo(&view, win);
    let root = second.path().canonicalize().unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_input("one");
    click(win, "project-label-1");
    win.update(|_, cx| assert!(view.read(cx).toast.is_none()));
    click(win, "project-label-0");
    switch_notice(&view, win, true, &["切换项目", "保存", "a.go"]);
    click(win, "close-project-1");
    switch_notice(&view, win, true, &["关闭项目", "保存", "a.go"]);
    click(win, "add-project");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Projects));
    click(win, "recent-1");
    switch_notice(&view, win, true, &["切换项目", "保存", "a.go"]);
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.tools.drafts.len() == 1
    });
    click(win, "add-project");
    click(win, "recent-1");
    switch_notice(&view, win, true, &["切换项目", "保存", "a.go"]);
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    click(win, "source-lock");
    win.simulate_input("two");
    click(win, "project-label-0");
    switch_notice(&view, win, true, &["切换项目", "保存", "2 个文件"]);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.root.as_ref(), Some(&root));
        assert_eq!(s.projects.len(), 2);
        assert!(s.tools.modified && s.tools.drafts.len() == 1);
    });
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    click(win, "dirty-tab-0");
    poll_until(&view, win, |s| !s.busy && s.tools.drafts.is_empty());
    click(win, "project-label-0");
    let other = first.path().canonicalize().unwrap();
    poll_until(&view, win, |s| s.root.as_ref() == Some(&other) && !s.busy);
    win.update(|w, cx| assert!(view.read(cx).feedback_toast(w, cx).is_none()));
    assert!(
        std::fs::read_to_string(root.join("a.go"))
            .unwrap()
            .contains("one")
    );
    assert!(
        std::fs::read_to_string(root.join("b.go"))
            .unwrap()
            .contains("two")
    );
}

#[gpui::test]
fn bookmark_confirmation_is_brief_and_does_not_steal_focus(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _tmp = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("alt-f3");
    win.run_until_parked();
    assert!(win.debug_bounds("feedback-toast").is_some());
    win.update(|_, cx| assert_eq!(view.read(cx).settings.bookmarks.len(), 1));
    win.simulate_keystrokes("alt-f3");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).settings.bookmarks.is_empty()));
    win.executor()
        .advance_clock(std::time::Duration::from_millis(2250));
    win.run_until_parked();
    win.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
    win.run_until_parked();
    // GPUI caches debug bounds across frames. Check the current element tree.
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.toast.is_none());
        assert!(s.feedback_toast(w, cx).is_none());
    });
}

#[gpui::test]
fn git_failure_banner_survives_refresh_and_opens_diagnostics(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let lock = root.join(".git/index.lock");
    let before = git(&root, &["diff", "--cached"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    std::fs::write(&lock, b"external operation").unwrap();
    click(cx, "toggle-file-0");
    poll_until(&view, cx, |s| !s.busy && s.feedback.is_some());
    assert_eq!(std::fs::read(&lock).unwrap(), b"external operation");
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(git(&root, &["diff", "--cached"]), before);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(15));
    cx.run_until_parked();
    assert!(cx.debug_bounds("git-error-banner").unwrap().size.width > px(900.));
    click(cx, "failure-log");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.page == Page::Settings && s.settings_section == super::super::settings::Section::Logs
        );
        assert!(s.log.last().unwrap().contains("失败"));
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    click(cx, "dismiss-failure");
    cx.update(|_, cx| assert!(view.read(cx).feedback.is_none()));
    click(cx, "toggle-file-0");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (0, 1));
    assert!(cx.debug_bounds("feedback-toast").is_some());
}

#[gpui::test]
fn merge_banner_opens_the_conflicted_file_without_changing_git_state(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("b.txt");
    git(&root, &["commit", "-qam", "before"]);
    git(&root, &["switch", "-qc", "incoming"]);
    std::fs::write(&path, "their change\n").unwrap();
    git(&root, &["commit", "-qam", "incoming"]);
    git(&root, &["switch", "-q", "main"]);
    std::fs::write(&path, "local change\n").unwrap();
    git(&root, &["commit", "-qam", "local"]);
    let merge = std::process::Command::new("git")
        .current_dir(&root)
        .args(["merge", "--no-commit", "incoming"])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    let unmerged = git(&root, &["ls-files", "-u"]);
    let disk = std::fs::read(&path).unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    assert!(cx.debug_bounds("conflict-banner").is_some());
    click(cx, "inspect-conflict");
    poll_until(&view, cx, |s| s.content_loaded && s.selected_conflict());
    assert!(
        cx.debug_bounds("conflict-banner")
            .unwrap()
            .contains(&cx.debug_bounds("resolve").unwrap().center())
    );
    click(cx, "resolve");
    poll_until(&view, cx, |s| s.editing_conflict);
    click(cx, "merge-ours-0");
    click(cx, "close-project-0");
    switch_notice(&view, cx, true, &["关闭项目", "合并编辑"]);
    cx.update(|_, cx| assert!(view.read(cx).editing_conflict));
    assert_eq!(git(&root, &["ls-files", "-u"]), unmerged);
    assert_eq!(std::fs::read(&path).unwrap(), disk);
}

#[cfg(unix)]
#[gpui::test]
fn save_error_banner_retries_the_same_dirty_file(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let root = dir.path();
    let path = root.join("a.go");
    let original = std::fs::read(&path).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && !s.busy);
    cx.simulate_keystrokes("cmd-e");
    cx.simulate_input("// draft\n");
    let expected = cx.update(|_, cx| view.read(cx).reader.read(cx).value().to_string());
    let permissions = std::fs::metadata(root).unwrap().permissions();
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o555)).unwrap();
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy);
    std::fs::set_permissions(root, permissions).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(cx.debug_bounds("save-error-banner").is_some());
    assert!(cx.debug_bounds("disk-banner").is_none());
    cx.update(|_, cx| assert!(view.read(cx).tools.modified));
    click(cx, "retry-save");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    cx.update(|_, cx| assert!(view.read(cx).feedback.is_none()));
}
