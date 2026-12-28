use super::*;
use std::path::Path;

fn rename(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let at = cx.debug_bounds(id).unwrap().center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down down down enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("rename-file").is_some());
}

#[gpui::test]
fn rename_active_markdown_preserves_editor(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("# 第一稿");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| {
        !s.busy && !s.tools.modified && s.automatic_refresh.is_none()
    });
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.toggle_bookmark(cx);
            s.reading.tabs.pin(Path::new("未命名.md"));
        })
    });
    cx.simulate_keystrokes("enter");
    cx.simulate_input("草稿");
    rename(cx, "file-2");
    cx.update(|_, cx| assert_eq!(view.read(cx).form.read(cx).value().as_str(), "未命名.md"));
    cx.simulate_input("笔记");
    cx.update(|_, cx| assert_eq!(view.read(cx).form.read(cx).value().as_str(), "笔记.md"));
    cx.simulate_keystrokes("enter");
    let new = Path::new("笔记.md");
    assert!(!repo.path().join("未命名.md").exists());
    assert_eq!(
        std::fs::read_to_string(repo.path().join(new)).unwrap(),
        "# 第一稿"
    );
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(new));
        assert_eq!(s.session.current().as_deref(), Some(new));
        assert!(s.reading.tabs.is_pinned(new));
        assert!(s.tools.editing && s.tools.modified && s.rendered.is_some());
        assert_eq!(s.reading.sources[new].git_path(), Some(new));
        assert_eq!(s.settings.bookmarks[0].path, new);
        assert!(
            s.reading
                .tabs
                .saved(Some(new))
                .iter()
                .any(|t| t.path == new)
        );
    });
    cx.simulate_input("继续");
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_input("完成");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join(new)).unwrap(),
        "# 第一稿\n草稿完成"
    );
    click(cx, "close-tab-0");
    cx.update(|_, cx| assert!(!view.read(cx).reading.tabs.paths().contains(&new.to_owned())));
    click(cx, "file-2");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.selected.as_deref() == Some(new)
    });
    assert!(!repo.path().join("未命名.md").exists());
}

#[gpui::test]
fn rename_other_file_keeps_selection_and_git_index(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(repo.path())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["add", "a.go", "b.go"]);
    git(&[
        "-c",
        "core.hooksPath=.git/hooks",
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "init",
    ]);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let original = std::fs::read_to_string(repo.path().join("a.go")).unwrap();
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("// parked");
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.tools.drafts.contains_key(Path::new("a.go"))
    });
    rename(cx, "file-0");
    cx.simulate_input("cancel");
    cx.simulate_keystrokes("escape");
    assert!(repo.path().join("a.go").exists());
    rename(cx, "file-0");
    for bad in ["b.go", "../outside", ".git", "sub/name", "  "] {
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(bad);
        cx.simulate_keystrokes("enter");
        cx.update(|_, cx| assert!(view.read(cx).tools.creation_error.is_some(), "{bad}"));
        assert!(repo.path().join("a.go").exists());
    }
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("renamed.go");
    click(cx, "submit-dialog");
    poll_until(&view, cx, |s| s.automatic_refresh.is_none() && !s.busy);
    let new = Path::new("renamed.go");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("b.go")));
        assert!(s.tools.drafts.contains_key(new));
        assert!(!s.files.contains(&Path::new("a.go").to_owned()));
        assert!(s.files.contains(&new.to_owned()));
        assert!(!s.session.retains(Path::new("a.go")));
        assert!(s.session.retains(new));
        let changes = &s.snapshot.as_ref().unwrap().changes;
        assert!(changes.iter().any(|c| c.path == new));
        assert!(
            changes
                .iter()
                .any(|c| c.path == Path::new("a.go") && c.worktree == 'D')
        );
    });
    assert_eq!(git(&["diff", "--cached", "--name-only"]), "");
    assert_eq!(git(&["show", ":a.go"]), original);
    click(cx, "tab-container-0");
    poll_until(&view, cx, |s| {
        s.selected.as_deref() == Some(new) && s.tools.modified
    });
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join(new)).unwrap(),
        format!("{original}// parked")
    );
}

#[gpui::test]
fn rename_filtered_file_and_change_extension(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().join("notes");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("first.txt"), "# 标题").unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(folder.path().to_owned(), cx)));
    poll_until(&view, cx, |s| {
        !s.busy && s.plain_folder && !s.files.is_empty()
    });
    cx.update(|w, cx| view.read(cx).filter.read(cx).focus_handle(cx).focus(w));
    cx.simulate_input("first");
    cx.run_until_parked();
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content_loaded && s.rendered.is_none());
    rename(cx, "file-1");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("guide.md");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.automatic_refresh.is_none());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new("notes/guide.md")));
        assert!(s.filter.read(cx).value().is_empty());
        assert!(s.rendered.is_some());
        assert_eq!(s.tree[1].path, Path::new("notes/guide.md"));
    });
    rename(cx, "file-1");
    cx.simulate_input("cancel");
    click(cx, "cancel-dialog");
    assert!(dir.join("guide.md").exists());
    rename(cx, "file-1");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("first.txt");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.automatic_refresh.is_none());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.rendered.is_none());
        assert_eq!(s.selected.as_deref(), Some(Path::new("notes/first.txt")));
        assert_eq!(s.reader.read(cx).value().as_str(), "# 标题");
    });
    assert!(!dir.join("guide.md").exists());
}

#[gpui::test]
fn new_folder_in_project_and_directory_survives_refresh(cx: &mut TestAppContext) {
    use super::compare::git;
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let root = repo.path();
    let status = git(root, &["status", "--porcelain"]);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("// 草稿");
    click(cx, "new-folder");
    cx.simulate_input("取消");
    cx.simulate_keystrokes("escape");
    assert!(!root.join("取消").exists());
    click(cx, "new-folder");
    for name in ["a.go", "../越界", ".git", "缺失/子目录"] {
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
        cx.update(|_, cx| assert!(view.read(cx).tools.creation_error.is_some(), "{name}"));
    }
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("笔记");
    click(cx, "submit-dialog");
    assert!(root.join("笔记").is_dir());
    cx.simulate_input("保留");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified && s.reader.read(cx).value().ends_with("// 草稿保留"));
        assert_eq!(s.selected.as_deref(), Some(Path::new("a.go")));
        assert!(s.tree[0].directory && s.tree[0].path == Path::new("笔记"));
        assert_eq!(s.files.len(), 2);
    });
    let open_menu = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let at = cx.debug_bounds(id).unwrap().center();
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    };
    open_menu(cx, "file-0");
    cx.simulate_keystrokes("down down down enter");
    cx.simulate_input("子目录");
    cx.simulate_keystrokes("enter");
    assert!(root.join("笔记/子目录").is_dir());
    assert_eq!(git(root, &["status", "--porcelain"]), status);
    click(cx, "collapse-all");
    click(cx, "expand-all");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.tree
                .iter()
                .any(|e| e.directory && e.path == Path::new("笔记/子目录"))
        );
        assert_eq!(s.files.len(), 2);
    });
    // A fresh load has no memory of the create dialog.
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.to_owned(), cx)));
    poll_until(&view, cx, |s| !s.busy && s.snapshot.is_some());
    click(cx, "expand-all");
    let row = cx.update(|_, cx| {
        view.read(cx)
            .tree
            .iter()
            .position(|e| e.directory && e.path == Path::new("笔记/子目录"))
            .unwrap()
    });
    open_menu(cx, if row == 0 { "file-0" } else { "file-1" });
    cx.simulate_keystrokes("down enter");
    cx.simulate_input("子目录里的内容");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(root.join("笔记/子目录/未命名.md")).unwrap(),
        "子目录里的内容"
    );
}

#[gpui::test]
fn new_folder_plain_refresh_and_remove(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::create_dir(root.join("空的")).unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.to_owned(), cx)));
    poll_until(&view, cx, |s| !s.busy && s.plain_folder);
    cx.update(|_, cx| assert_eq!(view.read(cx).tree.len(), 1));
    click(cx, "new-folder");
    cx.simulate_input("空的/新建");
    cx.simulate_keystrokes("enter");
    let path = root.join("空的/新建");
    assert!(path.is_dir());
    std::fs::remove_dir(&path).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.tree.len(), 1);
        assert_eq!(s.tree[0].path, Path::new("空的"));
        assert!(s.tree[0].directory && s.files.is_empty());
    });
}
