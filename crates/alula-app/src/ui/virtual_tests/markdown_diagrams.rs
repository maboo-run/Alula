use super::*;
use crate::ui::live_markdown::figures::{DRAWN_FIGURES, FIGURE_BOUNDS};

#[gpui::test]
fn markdown_diagrams_mermaid_switch_themes_and_edit(cx: &mut TestAppContext) {
    let raw = "```mermaid\nmindmap\n  root((笔记))\n    预览\n    编辑\n```\n\n```mmd\ngitGraph\n    commit id: \"init\"\n    branch feat\n    commit id: \"edit\"\n    checkout main\n    merge feat\n```\n\n尾段";
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1400.), px(1200.)));
    let _repo = test_repo(&view, win);
    click(win, "new-file");
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.to_owned())));
    win.simulate_keystrokes("cmd-v cmd-down");
    let bounds = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        FIGURE_BOUNDS.take();
        DRAWN_FIGURES.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        assert_eq!(
            DRAWN_FIGURES.take(),
            [0, raw.find("```mmd").unwrap()].into()
        );
        let paints = FIGURE_BOUNDS.take();
        let map = paints[0].0;
        let git = paints.last().unwrap().0;
        assert!(map.bottom() < git.top(), "{paints:?}");
        assert!(
            map.size.width < px(460.) && git.size.width < px(390.),
            "{paints:?}"
        );
        for (rect, mask) in paints {
            assert!(rect.is_contained_within(&mask), "{rect:?} {mask:?}");
        }
        [map, git]
    };
    let mut previous = None;
    for mode in [
        alula_platform::Theme::Light,
        alula_platform::Theme::Dark,
        alula_platform::Theme::Light,
    ] {
        win.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.settings.theme = mode;
                s.apply_theme(w, cx);
            })
        });
        let diagrams = bounds(win);
        if let Some(before) = previous {
            assert_eq!(diagrams, before);
        }
        for (diagram, declaration) in diagrams.into_iter().zip(["mindmap", "gitGraph"]) {
            win.simulate_click(diagram.center(), Modifiers::default());
            win.run_until_parked();
            win.update(|_, cx| {
                let line = view.read(cx).reader.read(cx).cursor_position().line;
                assert_eq!(raw.lines().nth(line as usize), Some(declaration));
            });
            let preview = win.debug_bounds("markdown-mermaid").unwrap();
            assert!(
                preview.size.height <= diagram.size.height + px(18.),
                "{preview:?}"
            );
            win.simulate_keystrokes("cmd-down");
            assert_eq!(bounds(win), diagrams);
        }
        previous = Some(diagrams);
    }
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
}

#[gpui::test]
fn markdown_diagrams_click_edit_undo_and_switch(cx: &mut TestAppContext) {
    let raw = "```plantuml\n@startuml\nA -> B: 确认\n@enduml\n```\n\n```dot\ndigraph { A -> B }\n```\n\n尾部";
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1400.), px(1600.)));
    let _repo = test_repo(&view, win);
    click(win, "new-file");
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.to_owned())));
    win.simulate_keystrokes("cmd-v");
    let redraw = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
    };
    win.simulate_keystrokes("cmd-down");
    redraw(win);
    DRAWN_FIGURES.take();
    FIGURE_BOUNDS.take();
    redraw(win);
    let starts = DRAWN_FIGURES.take();
    assert!(starts.contains(&0) && starts.contains(&raw.find("```dot").unwrap()));
    let bounds = FIGURE_BOUNDS.take();
    let first = bounds
        .iter()
        .map(|item| item.0)
        .min_by(|a, b| a.top().partial_cmp(&b.top()).unwrap())
        .unwrap();
    win.simulate_click(first.center(), Modifiers::default());
    redraw(win);
    assert!(win.debug_bounds("markdown-plantuml").is_some());
    win.simulate_keystrokes("home");
    win.simulate_input("invalid-");
    redraw(win);
    let buffer = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(
        win.debug_bounds("markdown-diagram-error").is_some(),
        "{buffer:?}"
    );
    win.simulate_keystrokes("cmd-z");
    redraw(win);
    assert!(win.debug_bounds("markdown-plantuml").is_some());
    win.simulate_keystrokes("cmd-down");
    FIGURE_BOUNDS.take();
    redraw(win);
    let bounds = FIGURE_BOUNDS.take();
    let last = bounds
        .iter()
        .map(|item| item.0)
        .max_by(|a, b| a.top().partial_cmp(&b.top()).unwrap())
        .unwrap();
    win.simulate_click(last.center(), Modifiers::default());
    redraw(win);
    assert!(win.debug_bounds("markdown-graphviz").is_some());
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
}
