use super::*;
use super::{
    compare::git, constant_references::check_token, navigation_feedback::command_click_at,
};
use std::{fs, path::Path, time::Duration};

#[gpui::test]
fn thrift_reader_preview_and_included_type_jump(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let api = format!(
        "include \"types.thrift\"\n// 中文🙂\nservice Catalog {{\n  types.Item lookup(1: i64 id)\n}}\n{}",
        "\n".repeat(80)
    );
    let types = "# 中文🙂\nstruct Item { 1: required i64 id }\n";
    fs::write(root.join("catalog.thrift"), &api).unwrap();
    fs::write(root.join("types.thrift"), types).unwrap();
    git(root, &["add", "."]);
    let status = git(root, &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 4);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == api);
    check_token(&view, win, "service", "keyword", false);
    check_token(&view, win, "lookup", "function", false);
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&2));
    click(win, "fold-row-2");
    win.run_until_parked();
    let method_visible = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            !view
                .read(cx)
                .reader
                .read(cx)
                .code_match_bounds(3, 13..19)
                .is_empty()
        })
    };
    assert!(!method_visible(win));
    click(win, "drawer");
    poll_until(&view, win, |s| s.drawers.outline.len() == 2);
    click(win, "outline-fold-0");
    click(win, "outline-fold-0");
    click(win, "outline-1");
    win.run_until_parked();
    assert!(method_visible(win));
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor(),
            api.find("lookup").unwrap()
        )
    });
    click(win, "drawer");
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    win.simulate_click(pane.center(), Modifiers::default());
    for delta in [-100., 150.] {
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    }
    let expect_item = |win: &mut gpui::VisualTestContext, path: &str, text: &str| {
        poll_until(&view, win, |s| {
            assert!(!s.settings.lsp_enabled && s.server.is_none());
            if let Some(notice) = &s.reading.notice {
                panic!("{path}: {}", notice.text);
            }
            s.content_loaded && s.content == text && s.reading.pending.is_none()
        });
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.selected.as_deref(), Some(Path::new(path)));
            assert_eq!(s.reader.read(cx).cursor(), text.find("Item").unwrap());
        });
    };
    command_click_at(&view, win, api.find("Item").unwrap() + 2);
    expect_item(win, "types.thrift", types);
    check_token(&view, win, "Item", "type", false);
    win.simulate_keystrokes("alt-f7");
    expect_item(win, "catalog.thrift", &api);
    win.simulate_keystrokes("cmd-b");
    expect_item(win, "types.thrift", types);
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == api);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("catalog.thrift");
    win.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, win, |s| s.reading.preview.is_some());
    check_token(&view, win, "service", "keyword", true);
    check_token(&view, win, "lookup", "function", true);
    let include = symbol_hover::hit(&view, win, "types");
    win.simulate_click(
        include,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, win, |s| {
        if let Some(notice) = &s.reading.notice {
            panic!("include: {}", notice.text);
        }
        s.reading.preview.as_ref().is_some_and(|t| {
            t.source.git_path() == Some(Path::new("types.thrift")) && t.verify(types)
        }) && s.lookup.pending_preview.is_none()
    });
    check_token(&view, win, "Item", "type", true);
    win.update(|_, cx| assert_eq!(view.read(cx).preview.read(cx).cursor(), 0));
    click(win, "preview-back");
    poll_until(&view, win, |s| {
        s.reading.preview.as_ref().is_some_and(|t| t.verify(&api))
            && s.lookup.pending_preview.is_none()
    });
    win.simulate_keystrokes("escape");
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == api);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("struct Update { 1: i64 key }");
    check_token(&view, win, "Update", "type", false);
    win.simulate_keystrokes("cmd-z");
    check_token(&view, win, "lookup", "function", false);
    assert_eq!(
        fs::read_to_string(root.join("catalog.thrift")).unwrap(),
        api
    );
    assert_eq!(git(root, &["status", "--porcelain"]), status);
}
