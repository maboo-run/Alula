use super::*;

#[gpui::test]
fn markdown_source_targets_still_reveal_source_after_outline_jumps(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let path = root.join("manual.md");
    let text = "# 开头\n\n**UniqueSearchWord**\n\n## 结尾\n";
    std::fs::write(&path, text.replace("UniqueSearchWord", "before")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "manual"]);
    std::fs::write(&path, text).unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.rendered.is_some());
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 2);
    click(cx, "outline-1");
    let check_source = |cx: &mut gpui::VisualTestContext, target: &str| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(
                s.selected.as_deref(),
                Some(std::path::Path::new("manual.md"))
            );
            assert_eq!(
                s.reader.read(cx).cursor(),
                text.find(target).unwrap(),
                "{target}"
            );
            assert!(s.rendered.is_none(), "expected source for {target}");
        });
    };
    click(cx, "search-project");
    cx.simulate_input("UniqueSearchWord");
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.session.offset() == text.find("Unique").unwrap()
    });
    check_source(cx, "Unique");
    cx.simulate_keystrokes("alt-f3");
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("cmd-l");
    cx.simulate_input("5");
    cx.simulate_keystrokes("enter");
    check_source(cx, "##");
    click(cx, "markdown-toggle");
    click(cx, "bookmarks");
    poll_until(&view, cx, |s| {
        s.bookmark_previews
            .as_ref()
            .is_some_and(|v| !v.lines.is_empty())
    });
    click(cx, "bookmark-preview-0");
    poll_until(&view, cx, |s| s.rendered.is_none());
    check_source(cx, "Unique");
    click(cx, "markdown-toggle");
    click(cx, "navigate-back");
    check_source(cx, "##");
    click(cx, "markdown-toggle");
    click(cx, "navigate-forward");
    check_source(cx, "Unique");
    click(cx, "markdown-toggle");
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    super::git_return::click_twice(cx, "cell-1-3");
    poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
    check_source(cx, "**Unique");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn markdown_outline_jumps_without_switching_views_or_losing_drafts(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let path = repo.path().join("guide.md");
    let disk = format!(
        "# 文档\n\n## 开头\n\n{}```md\n# 示例标题\n```\n\n### 详情\n\n## 结尾\n\n{}",
        "正文段落。\n\n".repeat(40),
        "结束段落。\n\n".repeat(20)
    );
    std::fs::write(&path, &disk).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 4);
    assert!(cx.debug_bounds("outline-count-4").is_some());
    click(cx, "outline-fold-1");
    let second = cx.debug_bounds("outline-1").unwrap();
    assert_eq!(
        cx.debug_bounds("outline-3").unwrap().top() - second.top(),
        px(28.)
    );
    click(cx, "outline-fold-1");
    click(cx, "outline-2");
    let check_jump = |cx: &mut gpui::VisualTestContext, title: &str, live: bool| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            let reader = s.reader.read(cx);
            assert_eq!(s.rendered.is_some(), live);
            assert_eq!(reader.cursor(), reader.value().find(title).unwrap());
            let (start, edges) = reader.visible_code_rows().unwrap();
            let row = reader.cursor_position().line as usize;
            assert!(
                (start..start + edges.len() - 1).contains(&row),
                "row={row}, start={start}, {edges:?}"
            );
        });
    };
    check_jump(cx, "详情", true);
    assert!(cx.debug_bounds("outline-active-2").is_some());
    let area = cx.debug_bounds("markdown-column").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -area.size.height)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("outline-active-3").is_some());
    click(cx, "outline-2");
    check_jump(cx, "详情", true);
    click(cx, "outline-1");
    check_jump(cx, "开头", true);
    click(cx, "navigate-back");
    check_jump(cx, "详情", true);
    click(cx, "navigate-forward");
    check_jump(cx, "开头", true);
    click(cx, "markdown-toggle");
    click(cx, "outline-filter");
    cx.simulate_input("结尾");
    cx.simulate_keystrokes("enter");
    check_jump(cx, "结尾", false);
    click(cx, "outline-filter");
    cx.simulate_keystrokes("escape");
    click(cx, "markdown-toggle");
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("# 引言\n\n");
    click(cx, "outline-3");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 5);
    check_jump(cx, "结尾", true);
    assert!(cx.debug_bounds("outline-active-4").is_some());
    cx.simulate_keystrokes("cmd-up");
    click(cx, "drawer");
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 5);
    assert!(cx.debug_bounds("outline-active-0").is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing && s.tools.modified);
        assert_eq!(
            s.reader.read(cx).value().as_str(),
            format!("# 引言\n\n{disk}")
        );
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), disk);
}
