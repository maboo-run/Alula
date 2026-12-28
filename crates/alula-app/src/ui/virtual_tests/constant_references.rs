use super::*;
use std::{fs, time::Duration};

// Exercise the very same line styles the native input requests for visible rows.
pub(super) fn check_token(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    needle: &str,
    kind: &str,
    preview: bool,
) {
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        let input = if preview { &s.preview } else { &s.reader }.read(cx);
        let text = input.value();
        let at = text.find(needle).unwrap() + needle.len() - 1;
        let row_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let row_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        let theme = &cx.theme().highlight_theme;
        let styles = input.code_styles(&(row_start..row_end), theme);
        let style = styles
            .iter()
            .find(|(r, _)| r.contains(&at))
            .and_then(|(_, s)| s.color);
        let expected = theme.style(kind).unwrap().color;
        assert_eq!(style, expected, "{needle} as {kind} at {at}");
        if kind != "constant" {
            assert_ne!(style, theme.style("constant").unwrap().color, "{needle}");
        }
    });
}

#[gpui::test]
fn package_constants_follow_the_visible_source_and_live_color(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let caller = "package demo\nimport cfg \"example/limits\"\n// 中文\nvar RequestSize = cfg.MaxRows + localRows\nfunc read(cfg Item) int { return cfg.MaxRows }\n";
    fs::write(root.join("go.mod"), "module example\ngo 1.22\n").unwrap();
    fs::create_dir(root.join("limits")).unwrap();
    fs::write(
        root.join("limits/limits.go"),
        "package limits\nconst MaxRows = 7\n",
    )
    .unwrap();
    fs::write(root.join("a.go"), caller).unwrap();
    fs::write(
        root.join("b.go"),
        "package demo\nconst localRows = 3\ntype Item struct { MaxRows int }\n",
    )
    .unwrap();
    let status = compare::git(root, &["status", "--porcelain"]);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    click(win, "color-token-8");
    click(win, "color-hex");
    win.simulate_input("#f517ac");
    click(win, "apply-color");
    win.simulate_keystrokes("escape");
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded && s.content == caller);
    check_token(&view, win, "= cfg.MaxRows", "constant", false);
    check_token(&view, win, "localRows", "constant", false);
    check_token(&view, win, "return cfg.MaxRows", "property", false);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("RequestSize");
    win.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, win, |s| s.reading.preview.is_some());
    check_token(&view, win, "= cfg.MaxRows", "constant", true);
    check_token(&view, win, "return cfg.MaxRows", "property", true);
    win.simulate_keystrokes("escape");
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    click(win, "color-token-8");
    click(win, "color-hex");
    win.simulate_input("#066aae");
    click(win, "apply-color");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        assert_eq!(
            cx.theme().highlight_theme.style("constant").unwrap().color,
            Some(gpui::rgb(0x066aae).into())
        )
    });
    check_token(&view, win, "= cfg.MaxRows", "constant", false);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(&caller.replace("cfg.MaxRows +", "cfg.Limitxx +"));
    win.executor().advance_clock(Duration::from_millis(220));
    check_token(&view, win, "= cfg.Limitxx", "property", false);
    win.simulate_keystrokes("cmd-z");
    win.executor().advance_clock(Duration::from_millis(220));
    check_token(&view, win, "= cfg.MaxRows", "constant", false);
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("type Item struct")
    });
    check_token(&view, win, "struct { MaxRows", "property", false);
    fs::write(
        root.join("limits/limits.go"),
        "package limits\nvar MaxRows = 7\n",
    )
    .unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded && s.content == caller);
    check_token(&view, win, "= cfg.MaxRows", "property", false);
    check_token(&view, win, "localRows", "constant", false);
    assert_eq!(fs::read_to_string(root.join("a.go")).unwrap(), caller);
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn parameter_references_follow_scope_in_reader_and_preview(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let caller =
        "package demo\nfunc report(order Item) int {\n  price := order.Price\n  return price\n}\n";
    fs::write(root.join("a.go"), caller).unwrap();
    let status = compare::git(root, &["status", "--porcelain"]);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded && s.content == caller);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    click(win, "color-token-16");
    click(win, "color-hex");
    win.simulate_input("#db27bd");
    click(win, "apply-color");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let theme = &cx.theme().highlight_theme;
        let parameter = theme.style("variable.special").unwrap().color;
        assert_eq!(parameter, Some(gpui::rgb(0xdb27bd).into()));
        assert_ne!(theme.style("variable").unwrap().color, parameter);
    });
    for preview in [false, true] {
        if preview {
            win.simulate_keystrokes("shift-cmd-f");
            win.simulate_input("report");
            win.executor().advance_clock(Duration::from_millis(200));
            poll_until(&view, win, |s| s.reading.preview.is_some());
        }
        check_token(&view, win, "report(order", "variable.special", preview);
        check_token(&view, win, ":= order", "variable.special", preview);
        check_token(&view, win, "order.Price", "property", preview);
        check_token(&view, win, "return price", "variable", preview);
    }
    win.simulate_keystrokes("escape");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(&caller.replace("order Item) int {", "item Item) int {\n  order := item"));
    win.executor().advance_clock(Duration::from_millis(220));
    check_token(&view, win, ":= order", "variable", false);
    check_token(&view, win, ":= item", "variable.special", false);
    win.simulate_keystrokes("cmd-z");
    win.executor().advance_clock(Duration::from_millis(220));
    check_token(&view, win, ":= order", "variable.special", false);
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    check_token(&view, win, "return n", "variable.special", false);
    assert_eq!(fs::read_to_string(root.join("a.go")).unwrap(), caller);
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn parameter_color_follows_the_file_language(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let samples = [
        ("c.c", "int run(int arg) { return arg; }", "return arg"),
        (
            "d.java",
            "class Sample { int run(int arg) { return arg; } }",
            "return arg",
        ),
        ("e.js", "function run(arg) { return arg; }", "return arg"),
        ("f.jsx", "const View = arg => <b>{arg}</b>;", "{arg"),
        (
            "g.php",
            "<?php function run($arg) { return $arg; }",
            "return $arg",
        ),
        ("h.py", "def run(arg):\n    return arg\n", "return arg"),
        ("i.rs", "fn run(arg: i32) -> i32 { arg }", "{ arg"),
        ("j.sh", "run() { echo \"$1\"; }", "$1"),
        (
            "k.ts",
            "function run(arg: string) { return arg; }",
            "return arg",
        ),
        (
            "l.tsx",
            "const View = (arg: string) => <b>{arg}</b>;",
            "{arg",
        ),
    ];
    for (name, text, _) in samples {
        fs::write(root.join(name), text).unwrap();
    }
    let status = compare::git(root, &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| {
        !s.busy && s.files.len() == samples.len() + 2
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    click(win, "color-token-16");
    click(win, "color-hex");
    win.simulate_input("#db27bd");
    click(win, "apply-color");
    win.simulate_keystrokes("escape");
    let rows = [
        "file-2", "file-3", "file-4", "file-5", "file-6", "file-7", "file-8", "file-9", "file-10",
        "file-11",
    ];
    assert_eq!(rows.len(), samples.len());
    for (row, (name, text, reference)) in rows.into_iter().zip(samples) {
        click(win, row);
        poll_until(&view, win, |s| s.content_loaded && s.content == text);
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).selected.as_deref(),
                Some(std::path::Path::new(name))
            );
            assert_eq!(
                cx.theme()
                    .highlight_theme
                    .style("variable.special")
                    .unwrap()
                    .color,
                Some(gpui::rgb(0xdb27bd).into()),
                "{name}"
            );
        });
        check_token(&view, win, reference, "variable.special", false);
        if name == "g.php" {
            check_token(&view, win, "return $", "variable.special", false);
        }
    }
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}
