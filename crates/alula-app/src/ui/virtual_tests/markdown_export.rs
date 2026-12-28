use super::*;
use std::fs;

#[gpui::test]
fn markdown_export_menu_uses_draft_and_declines_overwrites(cx: &mut TestAppContext) {
    let source = "# 原始标题\n\n- 项目";
    let (view, win, repo) = markdown_editing::note(cx, source);
    let original = repo.path().join("writing.md");
    let dest = tempfile::tempdir().unwrap();
    let target = dest.path().join("报告.html");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.simulate_input("草稿");
    click(win, "markdown-export");
    win.simulate_keystrokes("escape");
    assert!(!win.did_prompt_for_new_path());
    click(win, "markdown-export");
    win.simulate_keystrokes("down enter");
    assert!(win.did_prompt_for_new_path());
    win.simulate_new_path_selection(|dir| {
        assert_eq!(
            dir.canonicalize().unwrap(),
            repo.path().canonicalize().unwrap()
        );
        None
    });
    win.run_until_parked();
    assert!(!target.exists());
    click(win, "markdown-toggle");
    click(win, "markdown-export");
    win.simulate_keystrokes("down enter");
    win.simulate_new_path_selection(|_| Some(target.with_extension("")));
    poll_until(&view, win, |s| s.status.starts_with("已导出"));
    let html = fs::read_to_string(&target).unwrap();
    assert!(html.contains("<h1") && html.contains("原始标题") && html.contains("项目草稿"));
    assert_eq!(fs::read_to_string(&original).unwrap(), source);
    fs::write(&target, "旧内容").unwrap();
    click(win, "markdown-export");
    win.simulate_keystrokes("down enter");
    win.simulate_new_path_selection(|_| Some(target.clone()));
    poll_until(&view, win, |s| s.status.contains("已存在"));
    assert_eq!(fs::read_to_string(&target).unwrap(), "旧内容");
    assert_eq!(fs::read_to_string(&original).unwrap(), source);
    win.update(|_, cx| {
        let state = view.read(cx);
        assert!(state.unsaved_edits(cx));
        assert_eq!(
            state.reader.read(cx).value().as_str(),
            format!("{source}草稿")
        );
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn markdown_export_menu_writes_pdf(cx: &mut TestAppContext) {
    let (view, win, _repo) = markdown_editing::note(cx, "# 说明\n\n两行内容。");
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("说明.pdf");
    click(win, "markdown-export");
    win.simulate_keystrokes("down down enter");
    assert!(win.did_prompt_for_new_path());
    win.simulate_new_path_selection(|_| Some(target.clone()));
    poll_until(&view, win, |s| s.status.starts_with("已导出"));
    let bytes = fs::read(&target).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let (page, count) = alula_platform::preview::decode(&bytes, true, 1, 512).unwrap();
    assert_eq!(count, 1);
    assert!(page.pixels().filter(|p| p[0] < 180).count() > 10);
}
