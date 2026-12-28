use super::*;
use gpui::{EntityInputHandler, MouseButton};

#[gpui::test]
fn context_jump_uses_clicked_symbol_then_history_restores_it(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let store = tempfile::tempdir().unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings_store = Some(alula_platform::SettingsStore::new(
                store.path().join("settings.json"),
            ));
        })
    });
    let _tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.index_ready);
    let hit = cx.update(|w, cx| {
        let s = view.read(cx);
        let at = s.content.find("makeReport").unwrap() + 3;
        let rect = s.reading.bounds[0].get();
        let y = rect.top() + px(s.viewport.row_y(false, 1) + 6.);
        let x = s.reader.clone().update(cx, |r, cx| {
            assert_ne!(r.cursor(), at);
            r.bounds_for_range(at..at, rect, w, cx).unwrap().left()
        });
        point(x, y)
    });
    cx.simulate_mouse_down(hit, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(hit, MouseButton::Right, Modifiers::default());
    for id in ["menu-declaration", "menu-implementation", "menu-references"] {
        assert!(
            cx.debug_bounds(id).unwrap().top() < cx.debug_bounds("menu-bookmark").unwrap().top()
        );
    }
    click(cx, "menu-declaration");
    for _ in 0..2 {
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content.contains("func makeReport")
        });
        click(cx, "navigate-back");
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content.contains("func run")
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.reader.read(cx).cursor() >= s.content.find("makeReport").unwrap());
        });
        click(cx, "navigate-forward");
    }
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    let blank =
        cx.update(|_, cx| view.read(cx).reading.bounds[0].get().origin + point(px(450.), px(12.)));
    cx.simulate_mouse_down(blank, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(blank, MouseButton::Right, Modifiers::default());
    click(cx, "menu-back");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    cx.simulate_mouse_down(hit, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(hit, MouseButton::Right, Modifiers::default());
    click(cx, "menu-forward");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
}

#[gpui::test]
fn outline_collapse_filter_jump_and_bookmark_preview(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let code = "package demo\ntype Item struct {\n Label string\n Count int\n}\nfunc run() {}\n";
    std::fs::write(tmp.path().join("a.go"), code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 4);
    let original = cx.debug_bounds("outline-3").unwrap().top();
    click(cx, "outline-fold-0");
    assert!(cx.debug_bounds("outline-3").unwrap().top() < original);
    click(cx, "outline-filter");
    cx.simulate_input("count");
    cx.run_until_parked();
    click(cx, "outline-2");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor(), code.find("Count").unwrap());
    });
    click(cx, "outline-filter");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("label");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor(), code.find("Label").unwrap());
    });
    cx.simulate_keystrokes("cmd-f3");
    click(cx, "code");
    click(cx, "outline-filter");
    cx.simulate_keystrokes("cmd-a backspace");
    click(cx, "outline-fold-0");
    assert_eq!(cx.debug_bounds("outline-3").unwrap().top(), original);
    let row = cx.debug_bounds("outline-2").unwrap().center();
    cx.simulate_mouse_down(row, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(row, MouseButton::Right, Modifiers::default());
    click(cx, "menu-bookmark");
    click(cx, "bookmarks");
    cx.run_until_parked();
    poll_until(&view, cx, |s| {
        s.bookmark_previews
            .as_ref()
            .is_some_and(|p| p.lines == ["Count int"])
    });
    assert!(cx.debug_bounds("bookmark-preview-0").unwrap().size.height > px(8.));
    click(cx, "bookmark-preview-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.session.offset() == code.find("Count").unwrap()
    });
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("a.go")).unwrap(),
        code
    );
}

#[gpui::test]
fn reference_filter_keeps_correct_destination(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let mut code = String::from("package demo\nfunc report() {}\n");
    for i in 0..15 {
        code.push_str(&format!("func call{i}() {{ report() }}\n"));
    }
    std::fs::write(tmp.path().join("a.go"), &code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() == 16);
    click(cx, "outline-0");
    cx.simulate_keystrokes("alt-f7");
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    click(cx, "candidate-filter");
    cx.simulate_input("nonesuch");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert!(view.read(cx).reading.candidates.is_some()));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("call13");
    cx.simulate_keystrokes("enter");
    let offset = code.find("call13").unwrap() + "call13() { ".len();
    poll_until(&view, cx, |s| {
        s.reading.candidates.is_none() && s.session.offset() == offset
    });
}

#[gpui::test]
fn go_gutter_and_navigation_actions_share_targets(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let interface = "package demo\ntype Counter interface {\n Count() int\n}\n";
    let concrete = "package demo\ntype Stats struct{}\nfunc (s *Stats) Count() int { return 1 }\n";
    for (path, text) in [
        ("a.go", interface),
        ("b.go", concrete),
        ("go.mod", "module demo\ngo 1.22\n"),
    ] {
        std::fs::write(tmp.path().join(path), text).unwrap();
    }
    click(cx, "file-0");
    let wait = |cx: &mut gpui::VisualTestContext, content: &str| {
        poll_until(&view, cx, |s| {
            s.content_loaded
                && s.content == content
                && s.drawers.outline.len() == 2
                && !s.drawers.go_markers.is_empty()
        });
    };
    let jump = |cx: &mut gpui::VisualTestContext, row, arrow| {
        let gutter = cx.debug_bounds("source-gutter").unwrap();
        let y = cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(!s.settings.outline_open);
            assert_eq!(s.drawers.go_jump(row).unwrap().1, arrow);
            s.viewport.row_y(false, row) + 6.
        });
        cx.simulate_click(
            point(gutter.right() - px(8.), gutter.top() + px(y)),
            Modifiers::default(),
        );
    };
    wait(cx, interface);
    let _other = test_repo(&view, cx);
    click(cx, "project-label-0");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.content_loaded && s.content == interface);
        assert_eq!(s.drawers.outline.len(), 2);
    });
    wait(cx, interface);
    jump(cx, 1, "↓");
    wait(cx, concrete);
    let p = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let i = concrete.find("Count").unwrap() + 2;
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        p,
        Modifiers {
            platform: true,
            alt: true,
            ..Default::default()
        },
    );
    poll_until(&view, cx, |s| s.reading.notice.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.content, concrete);
        assert!(s.reading.candidates.is_none());
        assert!(
            s.reading
                .notice
                .as_ref()
                .unwrap()
                .text
                .contains("未找到实现")
        );
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::default());
    click(cx, "menu-interface");
    wait(cx, interface);
    cx.simulate_keystrokes("alt-cmd-left");
    wait(cx, concrete);
    jump(cx, 2, "↑");
    wait(cx, interface);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).session.offset(),
            interface.find("Count()").unwrap()
        )
    });
    cx.dispatch_action(super::super::GoImplementation);
    wait(cx, concrete);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).session.offset(),
            concrete.find("Count").unwrap()
        )
    });
    cx.dispatch_action(super::super::NavigateBack);
    wait(cx, interface);
    cx.dispatch_action(super::super::NavigateForward);
    wait(cx, concrete);
    cx.dispatch_action(super::super::GoLine);
    cx.simulate_input("1");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).cursor_position().line, 0);
        assert!(s.settings.bookmarks.is_empty());
    });
}

#[gpui::test]
fn annotated_python_candidates_filter_by_class_and_preserve_navigation(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let caller =
        "from rules import Rule\ndef read(strategy: Rule):\n    return strategy.lookup()\n";
    let mut definitions = String::from(
        "from abc import ABC, abstractmethod\nclass Rule(ABC):\n    @abstractmethod\n    def lookup(self): ...\n",
    );
    for i in 0..12 {
        definitions.push_str(&format!(
            "class Plan{i}(Rule):\n    def lookup(self): return {i}\n"
        ));
    }
    std::fs::write(root.join("main.py"), caller).unwrap();
    std::fs::write(root.join("rules.py"), &definitions).unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| {
        s.snapshot.is_some() && !s.busy && s.files.len() == 2
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    let hit = cx.update(|w, cx| {
        let s = view.read(cx);
        let at = caller.find("lookup").unwrap() + 2;
        let rect = s.reading.bounds[0].get();
        let y = rect.top() + px(s.viewport.row_y(false, 2) + 6.);
        let x = s.reader.clone().update(cx, |input, cx| {
            input.bounds_for_range(at..at, rect, w, cx).unwrap().left()
        });
        point(x, y)
    });
    cx.simulate_click(
        hit,
        Modifiers {
            alt: true,
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    cx.update(|_, cx| {
        let r = view.read(cx).reading.candidates.as_ref().unwrap();
        assert_eq!(r.targets.len(), 12);
        assert_eq!(r.method_labels[&0], "Plan0.lookup");
    });
    assert!(cx.debug_bounds("candidate-method-0").unwrap().size.width > px(40.));
    click(cx, "candidate-filter");
    cx.simulate_input("Plan10.lookup");
    cx.simulate_keystrokes("enter");
    let location = definitions.find("lookup(self): return 10").unwrap();
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == definitions && s.session.offset() == location
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    cx.simulate_keystrokes("cmd-b");
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.content == definitions
            && s.session.offset() == definitions.find("lookup").unwrap()
    });
    assert_eq!(
        std::fs::read_to_string(root.join("rules.py")).unwrap(),
        definitions
    );
}
