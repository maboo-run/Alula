//! Regressions for unusually long logical source lines.
use super::*;
use gpui::EntityInputHandler;
use gpui_component::{Rope, highlighter::SyntaxHighlighter};
use std::{fs, time::Instant};

#[test]
fn highlight_limit_counts_characters_and_preserves_neighboring_rows() {
    let theme = gpui_component::highlighter::HighlightTheme::default_dark();
    let mut syntax = SyntaxHighlighter::new("json");
    let sample = |len| format!("[\n\"{}\",\n42\n]", "界".repeat(len));
    for (len, plain) in [(9997, false), (9998, true), (9997, false)] {
        let text = sample(len);
        let next = text.find("42").unwrap();
        syntax.update(None, &Rope::from(text.as_str()));
        let runs = syntax.styles(&(2..next), &theme);
        assert_eq!(runs.iter().all(|(_, style)| style.color.is_none()), plain);
        assert!(
            syntax
                .styles(&(next..next + 2), &theme)
                .iter()
                .any(|(_, s)| s.color.is_some())
        );
    }
}

#[gpui::test]
fn minified_json_wraps_only_visible_rows_and_edits_the_original(cx: &mut TestAppContext) {
    let label = "minified sample for wrapping".repeat(12);
    exercise(cx, &label, 125);
}

#[gpui::test]
fn dense_json_skips_tokenization_and_edits_wrapped_tail(cx: &mut TestAppContext) {
    exercise(cx, "minified sample for wrapping", 980);
}

fn exercise(cx: &mut TestAppContext, label: &str, records: usize) {
    let (view, win) = workspace(cx);
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let record = format!(r#"{{"id":1,"label":"{label}","ok":true}},"#);
    let mut text = format!("[{}\"", record.repeat(records));
    let ending = "测试🙂_END_MARKER\"]";
    text.push_str(&"a".repeat(57_382 - text.chars().count() - ending.chars().count()));
    text.push_str(ending);
    let path = root.join("long.json");
    fs::write(&path, &text).unwrap();
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    let started = Instant::now();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let open = started.elapsed();
    let start = Instant::now();
    click(win, "wrap-code");
    win.run_until_parked();
    eprintln!(
        "57,382 chars, {records} records, open {open:?}, wrap {:?}",
        start.elapsed()
    );
    let marker = text.find("END_MARKER").unwrap();
    let rows = win.update(|_, cx| {
        let s = view.read(cx);
        let r = s.reader.read(cx);
        assert!(s.soft_wrap);
        assert_eq!(r.value().as_ref(), text);
        assert!(r.code_row_starts()[1] > 300);
        assert!(!r.code_match_bounds(0, 0..1).is_empty());
        assert!(r.code_match_bounds(0, marker..marker + 1).is_empty());
        r.code_row_starts()[1]
    });
    win.simulate_resize(size(px(1080.), px(770.)));
    win.run_until_parked();
    let bounds = win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.reader.read(cx).code_row_starts()[1] > rows);
        s.reading.bounds[0].get()
    });
    click(win, "source-lock");
    win.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let pos = win.update(|w, cx| {
        let reader = view.read(cx).reader.clone();
        reader.update(cx, |r, cx| {
            assert!(r.code_match_bounds(0, 0..1).is_empty());
            assert!(!r.code_match_bounds(0, marker..marker + 1).is_empty());
            let i = text[..marker].encode_utf16().count();
            let p = r.bounds_for_range(i..i, bounds, w, cx).unwrap().origin
                + point(px(0.), px(super::super::viewport::READER_INSET + 7.))
                - r.code_scroll();
            assert!(bounds.contains(&p), "{p:?} {bounds:?}");
            assert_eq!(r.index_for_mouse_position(p), marker);
            p
        })
    });
    win.simulate_click(pos, Modifiers::default());
    win.simulate_keystrokes("shift-right shift-right shift-right");
    win.simulate_input("Z");
    win.run_until_parked();
    let edited = text.replace("END_MARKER", "Z_MARKER");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), edited));
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), text));
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    win.simulate_keystrokes("shift-cmd-z cmd-s");
    poll_until(&view, win, |s| !s.tools.modified && !s.busy);
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.soft_wrap);
        assert_eq!(s.reader.read(cx).value().as_ref(), edited);
    });
    assert_eq!(fs::read(&path).unwrap(), edited.as_bytes());
}
