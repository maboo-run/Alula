use super::super::viewport::PAINTED_MATCHES;
use super::*;
use std::time::Duration;

#[gpui::test]
fn cursor_marks_identifiers_and_yields_to_find(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = test_repo(&view, win);
    let text = format!(
        "itemID + itemID + itemIDs + _itemID + ItemID + 订单号\n订单号 + itemID\n{}itemID\n",
        "\n".repeat(100)
    );
    std::fs::write(tmp.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_keystrokes("right right");
    win.executor().advance_clock(Duration::from_millis(250));
    win.run_until_parked();
    assert_eq!(PAINTED_MATCHES.get(), (3, 0));
    assert!(win.debug_bounds("word-marks-3").is_some());
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("订单号");
    win.run_until_parked();
    assert_eq!(PAINTED_MATCHES.get(), (2, 1));
    win.simulate_keystrokes("escape");
    win.simulate_keystrokes("cmd-l");
    win.simulate_input("2");
    win.simulate_keystrokes("enter right");
    win.executor().advance_clock(Duration::from_millis(250));
    win.run_until_parked();
    assert_eq!(PAINTED_MATCHES.get(), (2, 0));
    win.simulate_keystrokes("right right right");
    win.run_until_parked();
    assert_eq!(PAINTED_MATCHES.get(), (0, 0));
    click(win, "file-1");
    poll_until(&view, win, |s| s.content.contains("func makeReport"));
    win.update(|_, cx| assert!(!view.read(cx).tools.modified));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("a.go")).unwrap(),
        text
    );
}

#[gpui::test]
fn folded_source_preserves_bytes_positions_and_unlocks_for_edit(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = test_repo(&view, win);
    let source = "package demo\nfunc read() {\n    if enabled {\n        consume()\n    }\n}\nfunc write() {\n    save()\n}\n";
    std::fs::write(tmp.path().join("a.go"), source).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&1));
    let y = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).viewport.row_y(false, 6))
    };
    let fold = win.debug_bounds("fold-row-1").unwrap();
    let gutter = win.debug_bounds("source-gutter").unwrap();
    win.update(|_, cx| {
        let s = view.read(cx);
        let text = s.reading.bounds[0].get().left()
            + s.reader.read(cx).code_match_bounds(1, 0..1)[0].left();
        // No unused Go lane or five-digit padding on a short file.
        assert!(gutter.size.width <= px(18.));
        let digits = 2;
        let number_width =
            s.reader.read(cx).code_match_bounds(1, 0..1)[0].size.width * digits as f32;
        let space = fold.left() - gutter.right() - number_width;
        assert!((px(4.)..=px(9.)).contains(&space), "{space:?}");
        assert!((px(2.)..=px(4.)).contains(&(text - fold.right())));
        assert_eq!(fold.size.height, px(s.viewport.row_height()));
    });
    let before = y(win);
    click(win, "fold-row-1");
    win.run_until_parked();
    assert!(y(win) < before - 30.);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).value().as_str(), source);
        assert!(s.reader.read(cx).code_match_bounds(3, 8..15).is_empty());
        assert!(!s.tools.modified);
    });
    click(win, "fold-row-1");
    win.run_until_parked();
    assert_eq!(y(win), before);
    click(win, "fold-row-1");
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    assert!(y(win) < before - 30.);
    win.simulate_keystrokes("cmd-l");
    win.simulate_input("4");
    win.simulate_keystrokes("enter");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        let r = s.reader.read(cx);
        assert_eq!(r.cursor_position().line, 3);
        assert!(!r.code_match_bounds(3, 8..15).is_empty());
    });
    click(win, "fold-row-1");
    click(win, "source-lock");
    win.run_until_parked();
    assert_eq!(y(win), before);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing && !s.tools.modified);
        assert_eq!(s.reader.read(cx).value().as_str(), source);
    });
}

#[gpui::test]
fn fold_controls_follow_the_code_edge_when_scrolled_or_annotated(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let source = format!(
        "package demo\n{}func read() {{\n    consume()\n}}\n// {}\n{}",
        "// line\n".repeat(235),
        "x".repeat(340),
        "// line\n".repeat(80)
    );
    std::fs::write(root.join("a.go"), &source).unwrap();
    git(&root, &["add", "a.go"]);
    git(&root, &["commit", "-qm", "folds"]);
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&236));
    let (position, height) = win.update(|_, cx| {
        let s = view.read(cx);
        (s.reading.bounds[0].get().center(), s.viewport.row_height())
    });
    let scroll = |win: &mut gpui::VisualTestContext, x, y| {
        win.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    scroll(win, 0., -231. * height - 6.5);
    let toggle = |win: &mut gpui::VisualTestContext| {
        let fold = win.debug_bounds("fold-row-236").unwrap();
        win.update(|_, cx| {
            let s = view.read(cx);
            let pane = s.reading.bounds[0].get();
            let start = pane.left() + s.reader.read(cx).code_match_bounds(236, 0..1)[0].left();
            assert!(fold.left() >= start - px(18.) && fold.right() <= start - px(2.));
            assert!((fold.top() - pane.top() - px(s.viewport.row_y(false, 236))).abs() <= px(1.));
        });
        for closed in [true, false] {
            win.simulate_click(fold.center(), Modifiers::default());
            win.run_until_parked();
            win.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(s.reader.read(cx).code_folds().len(), usize::from(closed));
                assert!(s.settings.bookmarks.is_empty() && s.tools.review.is_none());
            });
        }
    };
    toggle(win);
    let fixed = win.debug_bounds("fold-row-236").unwrap();
    scroll(win, -13., 0.);
    win.update(|_, cx| assert_eq!(view.read(cx).viewport.x[0].get(), 13.));
    assert_eq!(win.debug_bounds("fold-row-236"), Some(fixed));
    toggle(win);
    scroll(win, -330., 0.);
    win.update(|_, cx| assert_eq!(view.read(cx).viewport.x[0].get(), 343.));
    assert_eq!(win.debug_bounds("fold-row-236"), Some(fixed));
    toggle(win);
    scroll(win, 330., 0.);
    scroll(win, 13., 0.);
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    toggle(win);
    toggle_source_blame(win);
    poll_until(&view, win, |s| s.annotations.is_some());
    toggle(win);
    toggle_source_blame(win);
    click(win, "settings");
    click(win, "settings-editor");
    click(win, "numbers");
    click(win, "settings");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).settings.hide_line_numbers));
    toggle(win);
    let fold = win.debug_bounds("fold-row-236").unwrap();
    let gutter = win.debug_bounds("source-gutter").unwrap();
    win.simulate_click(
        point(gutter.left() + px(8.), fold.center().y),
        Modifiers::default(),
    );
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.bookmark_at(236).is_some());
        assert!(s.reader.read(cx).code_folds().is_empty());
    });
    assert_eq!(std::fs::read_to_string(root.join("a.go")).unwrap(), source);
}

#[gpui::test]
fn line_numbers_toggle_bookmarks_even_after_editing_a_note(cx: &mut TestAppContext) {
    use super::compare::git;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path().canonicalize().unwrap();
    let status = git(&root, &["status", "--porcelain"]);
    let text = std::fs::read_to_string(root.join("a.go")).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && !s.source_changes.diff.blocks.is_empty()
    });
    let numbers = win.debug_bounds("source-numbers").unwrap();
    let line = point(
        numbers.center().x,
        win.debug_bounds("change-row-1").unwrap().center().y,
    );
    win.simulate_click(numbers.center(), Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).settings.bookmarks.is_empty()));
    for marked in [true, false, true] {
        win.simulate_click(line, Modifiers::default());
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.dialog == Dialog::None);
            assert_eq!(s.bookmark_at(1).is_some(), marked);
            assert_eq!(s.settings.bookmarks.len(), usize::from(marked));
        });
    }
    win.simulate_keystrokes("cmd-f3");
    click(win, "bookmark-edit-0");
    win.simulate_input("核对参数");
    click(win, "submit-dialog");
    assert!(win.debug_bounds("bookmark-note-0").is_some());
    click(win, "close-tab-0");
    win.update(|_, cx| assert!(view.read(cx).selected.is_none()));
    click(win, "bookmark-row-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == text && !s.source_changes.diff.blocks.is_empty()
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        let mark = s.bookmark_at(1).unwrap();
        assert_eq!(mark.root, root);
        assert_eq!(mark.path, std::path::Path::new("a.go"));
        assert_eq!(mark.note, "核对参数");
        assert_eq!(s.reader.read(cx).cursor_position().line, 1);
    });
    win.simulate_click(line, Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).settings.bookmarks.is_empty()));
    win.simulate_keystrokes("alt-f3");
    win.update(|_, cx| assert!(view.read(cx).bookmark_at(1).unwrap().note.is_empty()));
    let (row, icon) = super::super::gutter::PAINTED_BOOKMARK.get().unwrap();
    assert_eq!(row, 1);
    win.simulate_click(icon.center(), Modifiers::default());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.settings.bookmarks.is_empty());
        assert!(s.dialog == Dialog::None && s.source_changes.selected().is_none());
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(std::fs::read_to_string(root.join("a.go")).unwrap(), text);
}

#[gpui::test]
fn wide_change_targets_and_fixed_numbers_survive_horizontal_scroll(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!(
        "package example\nfunc read() {{\n    run(\"{}\")\n}}\n{}",
        "abcdef".repeat(110),
        "// more\n".repeat(120)
    );
    std::fs::write(repo.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.folding.blocks.contains_key(&1) && !s.source_changes.diff.blocks.is_empty()
    });
    let stripe = win.debug_bounds("change-row-1").unwrap();
    assert!(stripe.size.width >= px(16.), "{stripe:?}");
    let numbers = win.debug_bounds("source-numbers").unwrap();
    let arrow = win.debug_bounds("fold-row-1").unwrap();
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    assert!(stripe.right() <= numbers.left() && numbers.right() <= arrow.left());
    assert!(arrow.right() <= pane.left());
    for dx in [-242., -400., 642.] {
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        assert_eq!(win.debug_bounds("source-numbers"), Some(numbers));
        assert_eq!(win.debug_bounds("fold-row-1"), Some(arrow));
        assert_eq!(win.debug_bounds("change-row-1"), Some(stripe));
        win.update(|_, cx| assert_eq!(view.read(cx).viewport.x[0].get() > 0., dx < 0.));
        win.simulate_click(
            point(stripe.right() - px(1.), stripe.center().y),
            Modifiers::default(),
        );
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.source_changes.selected(), Some(0));
            assert!(s.settings.bookmarks.is_empty());
        });
        win.simulate_keystrokes("escape");
    }
    win.simulate_click(
        point(numbers.center().x, stripe.center().y),
        Modifiers::default(),
    );
    win.run_until_parked();
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.bookmark_at(1).is_some());
        assert!(s.source_changes.selected().is_none());
        let (row, icon) = super::super::gutter::PAINTED_BOOKMARK.get().unwrap();
        assert_eq!(row, 1);
        let ts = w.text_system();
        let font = ts.resolve_font(&gpui::font(cx.theme().mono_font_family.clone()));
        let size = px(s.settings.font_size);
        let baseline = stripe.top() + ts.baseline_offset(font, size, stripe.size.height);
        let center = baseline - ts.cap_height(font, size) / 2.;
        assert!(
            (icon.center().y - center).abs() < px(0.75),
            "icon {icon:?}, number center {center:?}"
        );
        assert!(icon.right() <= numbers.left() - px(2.));
    });
    click(win, "change-row-1");
    win.update(|_, cx| assert_eq!(view.read(cx).source_changes.selected(), Some(0)));
    for (position, dy) in [(numbers.center(), -240.), (stripe.center(), 240.)] {
        win.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.reader.read(cx).scroll_top(), px((-dy).max(0.)));
            assert!(s.source_changes.selected().is_none());
        });
    }
    assert_eq!(win.debug_bounds("fold-row-1"), Some(arrow));
    assert_eq!(
        std::fs::read_to_string(repo.path().join("a.go")).unwrap(),
        text
    );
}

#[gpui::test]
fn nested_folds_reveal_find_targets_and_preserve_following_hit_positions(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, win) = workspace(cx);
    let tmp = test_repo(&view, win);
    let source = format!(
        "package demo\nfunc read() {{\n if ok {{\n{}  innerCall()\n }}\n}}\nfunc later() {{\n innerCall()\n}}\n",
        "  // 中文\n".repeat(200)
    );
    std::fs::write(tmp.path().join("a.go"), &source).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&2));
    click(win, "fold-row-2");
    click(win, "fold-row-1");
    click(win, "fold-row-1");
    let pos = win.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(s.reader.read(cx).code_folds().first(), Some(&(3..205)));
        let rect = s.reading.bounds[0].get();
        let offset = source[..source.find("later").unwrap() + 2]
            .encode_utf16()
            .count();
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(offset..offset, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    win.simulate_click(pos, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 206));
    assert_eq!(PAINTED_MATCHES.get(), (1, 0));
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("innerCall");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        let input = s.reader.read(cx);
        assert!(input.code_folds().is_empty());
        assert_eq!(input.cursor_position().line, 203);
    });
    assert_eq!(PAINTED_MATCHES.get().1, 1);
    win.simulate_keystrokes("escape");
    click(win, "file-1");
    poll_until(&view, win, |s| s.content.contains("func makeReport"));
    click(win, "file-0");
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&1));
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).code_folds().is_empty()));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("a.go")).unwrap(),
        source
    );
}

#[gpui::test]
fn folded_rows_do_not_shorten_the_remaining_scroll_range(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = test_repo(&view, win);
    let source = format!(
        "package demo\nfunc read() {{\n{}}}\n{}",
        "  println(1)\n".repeat(400),
        "// 后续内容\n".repeat(110)
    );
    std::fs::write(tmp.path().join("a.go"), source).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.folding.blocks.contains_key(&1));
    click(win, "fold-row-1");
    let position = win.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    let scroll = |win: &mut gpui::VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        win.update(|_, cx| view.read(cx).reader.read(cx).scroll_top())
    };
    let top = scroll(win, -200.);
    assert!(top > px(0.));
    assert!(scroll(win, -200.) > top);
    assert!(scroll(win, 500.) < top);
    scroll(win, -250.);
    let first = win.update(|_, cx| view.read(cx).viewport.first_visible());
    assert!(first > 400);
    win.simulate_keystrokes("cmd-e");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.editing);
        assert!(s.viewport.first_visible().abs_diff(first) <= 1);
    });
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).code_folds().is_empty()));
}

#[gpui::test]
fn long_identifier_lines_only_paint_visible_occurrences(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = test_repo(&view, win);
    let text = "订单 + ".repeat(5500);
    std::fs::write(tmp.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_keystrokes("right");
    win.run_until_parked();
    assert!((1..200).contains(&PAINTED_MATCHES.get().0));
    win.simulate_keystrokes("alt-z");
    win.run_until_parked();
    assert!((1..2500).contains(&PAINTED_MATCHES.get().0));
    win.update(|_, cx| assert!(!view.read(cx).tools.modified));
}
