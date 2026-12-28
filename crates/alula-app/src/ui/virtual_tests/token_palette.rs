use super::*;
use gpui_component::{Rope, highlighter::SyntaxHighlighter};

#[test]
fn parameter_and_boolean_tokens_are_distinct_in_supported_grammars() {
    for (file, body) in [
        (
            "a.go",
            "package a\nfunc run(flag bool) bool { return flag == true }",
        ),
        ("a.rs", "fn run(flag: bool) -> bool { flag == true }"),
        ("a.c", "bool run(bool flag) { return flag == true; }"),
        (
            "a.java",
            "class A { boolean run(boolean flag) { return flag == true; } }",
        ),
        (
            "a.php",
            "<?php function run($flag) { return $flag == true; }",
        ),
        ("a.py", "def run(flag): return flag == True"),
        ("a.js", "function run(flag) { return flag == true; }"),
        (
            "a.ts",
            "function run(flag: boolean) { return flag == true; }",
        ),
        (
            "a.tsx",
            "function run(flag: boolean) { return flag == true; }",
        ),
    ] {
        let tokens = alula_code::highlight(std::path::Path::new(file), body).unwrap();
        let kind = |at| {
            tokens
                .iter()
                .find(|h| h.range.contains(&at))
                .map(|h| h.kind)
        };
        for (at, expected) in [
            (body.find("flag").unwrap(), "variable.special"),
            (body.rfind("flag").unwrap(), "variable.special"),
            (body.find("==").unwrap(), "operator"),
            (body.find('(').unwrap(), "punctuation.bracket"),
            (body.to_lowercase().find("true").unwrap(), "boolean"),
        ] {
            assert_eq!(kind(at), Some(expected), "{file} {at} {tokens:?}");
        }
    }
}

#[gpui::test]
fn extended_tokens_survive_edit_save_reset_and_reselect(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (_view, win) = workspace(cx);
    win.simulate_resize(size(px(1400.), px(1200.)));
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    let tokens = [
        ("color-token-11", "boolean", "true"),
        ("color-token-12", "operator", ":="),
        ("color-token-13", "punctuation", "."),
        ("color-token-14", "punctuation.bracket", "("),
        ("color-token-15", "string.escape", r"\n"),
        ("color-token-16", "variable.special", "order"),
        ("color-token-17", "tag", "article"),
        ("color-token-18", "attribute", "class"),
        ("color-token-19", "comment.doc", "订单"),
    ];
    let check = |win: &mut gpui::VisualTestContext, key, needle: &str, expected| {
        win.update(|_, cx| {
            let theme = &cx.theme().highlight_theme;
            let (preview, tokens) = super::super::preferences::editor_sample(key);
            assert_eq!(preview.lines().count(), 6);
            let at = preview.find(needle).unwrap();
            if key == "variable.special" {
                let positions = preview.match_indices(needle).map(|(i,_)| i).collect::<Vec<_>>();
                assert!(positions.len() >= 2);
                for pos in positions {
                    let token = tokens.iter().find(|h| h.range.contains(&pos)).unwrap();
                    assert_eq!(token.kind, key);
                }
            }
            assert!(tokens.windows(2).all(|pair| pair[0].range.end <= pair[1].range.start));
            let token = tokens.iter().find(|token| token.range.contains(&at)).unwrap();
            assert_eq!(theme.style.syntax.style(token.kind).unwrap().color,
                Some(gpui::rgb(expected).into()), "preview {key}: {token:?}");
            let (language, text) = match key {
                "tag" | "attribute" => ("html", r#"<article class="card"></article>"#),
                "comment.doc" => ("rust", "/// 订单\nstruct Order;"),
                _ => ("go", "package demo\nfunc Total(order Order) { price := order.Price; println(true, \"\\n\") }"),
            };
            let mut editor = SyntaxHighlighter::new(language);
            editor.update(None, &Rope::from(text));
            let byte = text.find(needle).unwrap();
            let runs = editor.styles(&(0..text.len()), theme);
            let color = runs.iter().find(|(r, _)| r.contains(&byte)).and_then(|(_, s)| s.color);
            assert_eq!(color, Some(gpui::rgb(expected).into()), "{key} {needle} {runs:?}");
        });
    };
    for (i, (id, key, needle)) in tokens.iter().copied().enumerate() {
        click(win, id);
        click(win, "color-hex");
        let value = 0xc51020 + i as u32;
        win.simulate_input(&format!("#{value:06X}"));
        click(win, "apply-color");
        check(win, key, needle, value);
    }
    click(win, "save-scheme");
    win.simulate_input("Extended");
    win.simulate_keystrokes("enter");
    click(win, "reset-palette");
    click(win, "color-theme-picker");
    click(win, "color-theme-Extended");
    for (i, (_, key, needle)) in tokens.iter().copied().enumerate() {
        check(win, key, needle, 0xc51020 + i as u32);
    }
    win.simulate_resize(size(px(820.), px(510.)));
    let pane = win.debug_bounds("settings-content").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-1400.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    for id in ["color-token-19", "apply-color"] {
        assert!(
            pane.contains(&win.debug_bounds(id).unwrap().center()),
            "{id}"
        );
    }
}
