//! Both file pickers operate on project-relative paths, never search hits.
use super::*;
use std::{fs, path::Path};

fn files(view: &gpui::Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> tempfile::TempDir {
    let tmp = test_repo(view, cx);
    for path in [
        "billing/InvoiceService.java",
        "api/InvoiceService.java",
        "web/订单列表.ts",
    ] {
        let file = tmp.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, path).unwrap();
    }
    for i in 0..45 {
        let name = format!("Batch{i:02}.rs");
        fs::write(tmp.path().join("api").join(&name), name).unwrap();
    }
    click(cx, "refresh");
    poll_until(view, cx, |s| s.files.len() == 50 && !s.busy);
    tmp
}

#[gpui::test]
fn opens_abbreviations_paths_and_recent_files_without_changing_search(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _tmp = files(&view, cx);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("unrelated");
    cx.simulate_keystrokes("escape cmd-p");
    let card = cx
        .debug_bounds("quick-open-card")
        .expect("quick open missing");
    assert!(
        (card.center().x - px(700.)).abs() <= px(2.)
            && (card.center().y - px(450.)).abs() <= px(2.)
    );
    cx.simulate_input("invs");
    cx.run_until_parked();
    assert!(cx.debug_bounds("quick-open-count-2").is_some());
    cx.simulate_keystrokes("down up down enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "billing/InvoiceService.java"
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.page == Page::Code);
        assert_eq!(s.query.read(cx).value().as_str(), "unrelated");
        assert!(
            !s.reading
                .tabs
                .is_preview(Path::new("billing/InvoiceService.java"))
        );
    });
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("api/invs");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "api/InvoiceService.java"
    });
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("订单");
    cx.run_until_parked();
    click(cx, "quick-result-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "web/订单列表.ts"
    });
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert!(cx.debug_bounds("quick-open-recent").is_some());
    click(cx, "quick-result-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "api/InvoiceService.java"
    });
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("...no-file...");
    cx.run_until_parked();
    assert!(cx.debug_bounds("quick-open-empty").is_some());
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert!(view.read(cx).overlay != Overlay::None));
    cx.simulate_click(point(px(30.), px(200.)), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    cx.simulate_keystrokes("shift-cmd-f");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Search));
}

#[gpui::test]
fn virtual_rows_scroll_and_escape_returns_focus_to_unsaved_editor(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = files(&view, cx);
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("batch");
    cx.run_until_parked();
    let list = cx.debug_bounds("quick-list").unwrap();
    assert!(cx.debug_bounds("quick-open-count-45").is_some());
    cx.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-6000.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(list.contains(&cx.debug_bounds("quick-result-44").unwrap().center()));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(list.contains(&cx.debug_bounds("quick-picked-1").unwrap().center()));
    cx.simulate_keystrokes("end up enter");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "Batch43.rs");
    cx.simulate_keystrokes("cmd-e");
    cx.simulate_input("draft");
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("batch00");
    cx.simulate_keystrokes("escape");
    cx.simulate_input("kept");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.tools.editing && s.tools.modified && s.reader.read(cx).value().contains("draftkept")
        );
    });
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("batch00");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "Batch00.rs");
    cx.simulate_keystrokes("cmd-p down enter");
    poll_until(&view, cx, |s| {
        s.tools.modified && s.content_loaded && s.content == "Batch43.rs"
    });
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().contains("draftkept")));
    assert_eq!(
        fs::read_to_string(tmp.path().join("api/Batch43.rs")).unwrap(),
        "Batch43.rs"
    );
}

#[gpui::test]
fn file_filter_skips_directories_and_opens_the_keyboard_selection(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _tmp = files(&view, cx);
    click(cx, "change-filter");
    cx.simulate_input("invoice");
    cx.run_until_parked();
    assert!(cx.debug_bounds("tree-picked-1").is_some());
    cx.simulate_keystrokes("down");
    assert!(cx.debug_bounds("tree-picked-3").is_some());
    cx.simulate_keystrokes("up enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "api/InvoiceService.java"
    });
    click(cx, "change-filter");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("billing/invoice");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "billing/InvoiceService.java"
    });
    click(cx, "change-filter");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("no-such-name");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).content, "billing/InvoiceService.java"));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).filter.read(cx).value().is_empty()));
    cx.simulate_input("Batch");
    for _ in 0..38 {
        cx.simulate_keystrokes("down");
    }
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reading
                .tree_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y
                < px(0.)
        )
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "Batch38.rs");
}

#[gpui::test]
fn custom_quick_open_binding(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-keys");
    click(cx, "shortcut-query");
    cx.simulate_input("快速打开");
    cx.run_until_parked();
    click(cx, "shortcut-quickOpen");
    cx.simulate_keystrokes("alt-cmd-p");
    click(cx, "save-shortcut");
    cx.simulate_keystrokes("escape cmd-p");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    cx.simulate_keystrokes("alt-cmd-p");
    assert!(cx.debug_bounds("quick-open-card").is_some());
}

#[gpui::test]
fn menu_and_fast_typing_in_large_inventory(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            let files = Arc::make_mut(&mut s.files);
            files.extend((0..25000).map(|i| format!("src/Module{i:05}.rs").into()));
        })
    });
    cx.dispatch_action(super::super::QuickOpen);
    cx.simulate_input("module");
    cx.run_until_parked();
    assert!(cx.debug_bounds("quick-open-count-25000").is_some());
    cx.simulate_keystrokes("end");
    let bottom = cx.debug_bounds("quick-picked-24999").unwrap();
    assert!(
        cx.debug_bounds("quick-list")
            .unwrap()
            .contains(&bottom.center())
    );
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("module012");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).selected.is_none()));
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("a.go");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("b.go");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.selected.as_deref() == Some(Path::new("b.go"))
    });
    cx.simulate_keystrokes("cmd-w cmd-p");
    cx.run_until_parked();
    assert!(cx.debug_bounds("quick-open-recent").is_some());
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.selected.as_deref() == Some(Path::new("b.go"))
    });
}

#[gpui::test]
fn composing_text_does_not_confirm_a_file(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let _repo = files(&view, cx);
    for quick in [true, false] {
        if quick {
            cx.simulate_keystrokes("cmd-p");
        } else {
            click(cx, "change-filter");
        }
        let field = cx.update(|_, cx| {
            let s = view.read(cx);
            if quick {
                s.quick.input.clone()
            } else {
                s.filter.clone()
            }
        });
        cx.update(|w, cx| {
            field.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, "invoice", None, w, cx)
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.overlay == Overlay::QuickOpen, quick);
            assert!(s.selected.is_none());
        });
        cx.simulate_input("订单");
        cx.simulate_keystrokes(if quick { "escape" } else { "enter" });
    }
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == "web/订单列表.ts"
    });
}
