use super::markdown_editing::note;
use super::*;
use crate::ui::live_markdown::FRAME;
use gpui::{MouseButton::Left, VisualTestContext};

#[gpui::test]
fn alula_selection_last_glyph_uses_its_own_midpoint(cx: &mut TestAppContext) {
    let text =
        "1. 甲\n2. 乙丙\n3. AB\n\n丁\n\nC\n\n前文<br>换行\n\n| 左 | 右 |\n|---|---|\n| 单 | 双 |";
    let (view, win, _repo) = note(cx, text);
    click(win, "source-lock");
    win.run_until_parked();
    for glyph in ["甲", "丙", "B", "丁", "C", "行", "双"] {
        let start = text.find(glyph).unwrap();
        let end = start + glyph.len();
        let rect = win.update(|_, cx| view.read(cx).reader.read(cx).range_rects(start..end)[0]);
        for (x, expected) in [
            (rect.left() + px(0.5), start),
            (rect.right() - px(0.5), end),
            (rect.right() + px(3.), end),
        ] {
            win.simulate_click(point(x, rect.center().y), Modifiers::default());
            win.run_until_parked();
            win.update(|_, cx| {
                assert_eq!(
                    view.read(cx).reader.read(cx).cursor(),
                    expected,
                    "{glyph} at {x:?}"
                )
            });
        }
    }
}

#[gpui::test]
fn alula_selection_mixed_list_includes_every_marker(cx: &mut TestAppContext) {
    let list = "1. 日期\n   - 说明\n2. 两个日期\n   - [ ] 尚未确认\n3. 最后";
    let text = format!("开头\n\n{list}\n\n{}", "后文\n".repeat(48));
    let (view, win, repo) = note(cx, &text);
    let start = text.find(list).unwrap();
    let range = start..start + list.len();
    let selection = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|w, cx| view.update(cx, |s, cx| s.source_selection(w, cx)))
    };
    let boxes = |win: &mut VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).range_rects(range.clone()))
    };
    let check = |win: &mut VisualTestContext| {
        assert_eq!(selection(win), range);
        let boxes = boxes(win);
        assert_eq!(boxes.len(), 5);
        FRAME.with_borrow(|frame| {
            assert_eq!(frame.list_rows.len(), boxes.len());
            for (rect, &(_, row, marker, body)) in boxes.iter().zip(&frame.list_rows) {
                assert_eq!(rect.top(), row.top());
                assert_eq!(rect.bottom(), row.bottom());
                assert!(
                    rect.left() <= marker && rect.right() > body,
                    "{rect:?} {marker:?} {body:?}"
                );
            }
            assert!(boxes[3].contains(&frame.tasks[0].center()));
        });
        win.simulate_keystrokes("cmd-c");
        win.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), list));
    };
    for edit in [false, true] {
        if edit {
            click(win, "source-lock");
            win.run_until_parked();
        }
        let rows = boxes(win);
        let first = point(rows[0].left() + px(0.5), rows[0].center().y);
        let last = point(rows[4].right() + px(8.), rows[4].center().y);
        for (from, to) in [(first, last), (last, first)] {
            win.simulate_mouse_down(from, Left, Modifiers::default());
            win.simulate_mouse_move(to, Left, Modifiers::default());
            win.simulate_mouse_up(to, Left, Modifiers::default());
            check(win);
            if edit && from == first {
                win.simulate_keystrokes("shift-left");
                assert_eq!(selection(win), start..range.end - "后".len());
                win.simulate_keystrokes("shift-right");
                check(win);
                for dy in [-25., 25.] {
                    win.simulate_event(ScrollWheelEvent {
                        position: last,
                        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                        touch_phase: TouchPhase::Started,
                        ..Default::default()
                    });
                    check(win);
                    assert_eq!(boxes(win)[0].top(), rows[0].top() + px(dy.min(0.)));
                }
            }
            win.simulate_click(last, Modifiers::default());
            assert!(selection(win).is_empty());
        }
        // Starting at the visible body must leave the bullet unselected.
        let body = FRAME.with_borrow(|f| f.list_rows[1].3);
        let from = point(body + px(0.5), rows[1].center().y);
        win.simulate_mouse_down(from, Left, Modifiers::default());
        win.simulate_mouse_move(last, Left, Modifiers::default());
        win.simulate_mouse_up(last, Left, Modifiers::default());
        let part = selection(win);
        assert_eq!(part, text.find("说明").unwrap()..range.end);
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).range_rects(part)[0].left(),
                body
            )
        });
        if edit {
            win.simulate_click(first, Modifiers::default());
            for (keys, count, end) in [
                ("shift-down shift-down", 2, "2. 两个日期"),
                ("shift-up", 1, "   - 说明"),
            ] {
                win.simulate_keystrokes(keys);
                let part = selection(win);
                assert_eq!(part, start..text.find(end).unwrap());
                win.update(|_, cx| {
                    assert_eq!(
                        view.read(cx).reader.read(cx).range_rects(part),
                        rows[..count]
                    )
                });
            }
        }
        win.simulate_click(last, Modifiers::default());
    }
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    assert_eq!(boxes(win).len(), 5);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn alula_selection_soft_wrap_stops_at_the_last_selected_glyph(cx: &mut TestAppContext) {
    check_wrap_boundary(cx, "", "");
}

#[gpui::test]
fn alula_selection_list_wrap_keeps_the_caret_on_the_clicked_row(cx: &mut TestAppContext) {
    check_wrap_boundary(cx, "9. 父项\n   1. ", "<br>继续\n10. 后文");
}

fn check_wrap_boundary(cx: &mut TestAppContext, prefix: &str, suffix: &str) {
    let text = format!("{prefix}{}{suffix}", "连续的正文".repeat(45));
    let (view, win, _repo) = note(cx, &text);
    let boxes = |win: &mut VisualTestContext, range| {
        win.update(|_, cx| view.read(cx).reader.read(cx).range_rects(range))
    };
    let drag = |win: &mut VisualTestContext, from, to| {
        win.simulate_mouse_down(from, Left, Modifiers::default());
        win.simulate_mouse_move(to, Left, Modifiers::default());
        win.simulate_mouse_up(to, Left, Modifiers::default());
        win.run_until_parked();
        win.update(|w, cx| view.update(cx, |s, cx| s.source_selection(w, cx)))
    };
    for (width, edit) in [(1400., false), (930., true)] {
        if edit {
            click(win, "source-lock");
        }
        win.simulate_resize(size(px(width), px(900.)));
        win.run_until_parked();
        let rows = boxes(win, prefix.len()..text.len() - suffix.len());
        assert!(rows.len() > 2);
        let first = point(rows[0].left() + px(0.5), rows[0].center().y);
        let second = point(rows[1].left() + px(0.5), rows[1].center().y);
        let range = drag(win, first, second);
        assert_eq!(range.start, prefix.len());
        assert!(range.len() > "连续".len());
        assert_eq!(
            boxes(win, range.clone()),
            [rows[0]],
            "extra row at a soft wrap"
        );
        let right = point(rows[0].right() + px(0.5), first.y);
        assert_eq!(
            drag(win, first, right),
            range,
            "missing final wrapped glyph"
        );
        assert_eq!(drag(win, right, first), range, "reverse drag at a wrap");
        win.simulate_keystrokes("cmd-c");
        win.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                text[range.clone()]
            )
        });
        if edit {
            win.simulate_click(first, Modifiers::default());
            win.simulate_click(
                right,
                Modifiers {
                    shift: true,
                    ..Default::default()
                },
            );
            win.run_until_parked();
            win.update(|w, cx| {
                view.update(cx, |s, cx| assert_eq!(s.source_selection(w, cx), range))
            });
            // A click still positions the caret on the row that was hit.
            win.simulate_click(right, Modifiers::default());
            win.run_until_parked();
            let cursor = |win: &mut VisualTestContext| {
                win.update(|_, cx| view.read(cx).reader.read(cx).cursor())
            };
            let last = text[..range.end].char_indices().next_back().unwrap().0;
            assert_eq!(cursor(win), last);
            win.simulate_keystrokes("right");
            assert_eq!(cursor(win), range.end);
            win.simulate_keystrokes("left");
            assert_eq!(cursor(win), last);
        }
    }
}
