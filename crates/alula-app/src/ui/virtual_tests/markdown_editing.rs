use super::*;
use crate::ui::live_markdown::FRAME;
use gpui::{Entity, FontWeight, MouseButton, Pixels, Point, VisualTestContext};
use std::fs;

pub(super) fn note<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (
    Entity<Workspace>,
    &'a mut VisualTestContext,
    tempfile::TempDir,
) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    fs::write(repo.path().join("writing.md"), text).unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    (view, win, repo)
}

fn buffer(view: &Entity<Workspace>, win: &mut VisualTestContext) -> String {
    win.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
}

#[gpui::test]
fn ordered_list_snaps_mixed_siblings_in_read_and_edit_modes(cx: &mut TestAppContext) {
    let text = "- 举例\n  1. 甲\n  - 展示 A\n  2.  乙\n  - 展示 B\n   3. 丙\n  - 展示 C\n\n正文\n\n 9) 九\n10) 十\n    - 子项\n11) 十一\n\n尾段\n\n    1. 代码";
    let (view, win, repo) = note(cx, text);
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        let mut left = |s: &str| {
            let at = text.find(s).unwrap();
            win.update(|_, cx| {
                view.read(cx).reader.read(cx).range_rects(at..at + s.len())[0].left()
            })
        };
        assert_eq!(left("1."), left("2."));
        assert_eq!(left("2."), left("3."));
        assert_eq!(left("甲"), left("乙"));
        assert_eq!(left("乙"), left("丙"));
        assert!(left("1.") > left("- 举例"));
        assert_eq!(left("9)"), left("10)"));
        assert_eq!(left("九"), left("十"));
        assert_eq!(left("十"), left("十一"));
        let rows = FRAME.with_borrow(|f| f.list_rows.clone());
        assert_eq!(rows.len(), 11, "{rows:?}");
        assert_eq!(rows[1].2, rows[0].3);
        assert_eq!(rows[2].2, rows[4].2);
        assert_eq!(rows[4].2, rows[6].2);
        assert_eq!(rows[9].2, rows[8].3);
        rows
    };
    let rows = check(win);
    click(win, "source-lock");
    assert_eq!(check(win), rows);
    let (_, row, _, body) = rows[5];
    win.simulate_click(point(body + px(0.5), row.center().y), Modifiers::default());
    win.simulate_input("新");
    assert_eq!(buffer(&view, win), text.replace("丙", "新丙"));
    win.simulate_keystrokes("cmd-z");
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), text);
    click(win, "markdown-toggle");
    check(win);
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    check(win);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn ordered_list_edit_snaps_without_reformatting_neighbors(cx: &mut TestAppContext) {
    let raw = "1. 甲\n 2.  乙\n  3. 丙";
    let (view, win, repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up down end enter");
    win.simulate_input("新");
    let added = "1. 甲\n 2.  乙\n3. 新\n  4. 丙";
    assert_eq!(buffer(&view, win), added);
    let columns = |win: &mut VisualTestContext| {
        win.run_until_parked();
        FRAME.with_borrow(|f| f.list_rows.iter().map(|r| (r.2, r.3)).collect::<Vec<_>>())
    };
    let flat = columns(win);
    assert_eq!(flat, vec![flat[0]; 4]);
    for _ in 0..2 {
        win.simulate_keystrokes("tab");
        assert_eq!(buffer(&view, win), "1. 甲\n 2.  乙\n     1. 新\n  3. 丙");
        let nested = columns(win);
        assert_eq!(nested[2].0, nested[1].1);
        assert_eq!(nested[3], flat[3]);
        win.simulate_keystrokes("shift-tab");
        assert_eq!(columns(win), flat);
        assert_eq!(buffer(&view, win), added);
    }
    win.simulate_keystrokes("cmd-z shift-cmd-z");
    assert_eq!(columns(win), flat);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        added
    );
}

#[gpui::test]
fn alula_smart_bullet_margin_stays_at_line_boundaries(cx: &mut TestAppContext) {
    let text = "- 摘要\n  - 甲\n  - 乙\n- 末尾";
    let (view, win, _repo) = note(cx, text);
    click(win, "source-lock");
    for (keys, end) in [
        ("cmd-up shift-down", "  - 甲"),
        ("shift-down", "  - 乙"),
        ("shift-up", "  - 甲"),
    ] {
        win.simulate_keystrokes(keys);
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).code_selection(),
                0..text.find(end).unwrap()
            );
        });
    }
}

#[gpui::test]
fn ordered_list_tab_joins_existing_children_one_level_at_a_time(cx: &mut TestAppContext) {
    let raw = "1. 甲\n   1. 子项\n      - 说明\n2. 乙\n3. 丙";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down up end tab");
    let nested = "1. 甲\n   1. 子项\n      - 说明\n   2. 乙\n2. 丙";
    assert_eq!(buffer(&view, win), nested);
    win.run_until_parked();
    FRAME.with_borrow(|f| {
        assert_eq!(f.list_rows[1].2, f.list_rows[3].2);
        assert_eq!(f.list_rows[1].3, f.list_rows[3].3);
    });
    win.simulate_keystrokes("shift-tab");
    assert_eq!(buffer(&view, win), raw);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), nested);
}

#[gpui::test]
fn ordered_list_wrapped_body_stays_inside_column(cx: &mut TestAppContext) {
    let text = format!(
        "9. 父项\n   1. {}<br>继续\n10. 后文",
        "窄窗口中折行的说明文字".repeat(20)
    );
    let (view, win, _repo) = note(cx, &text);
    for width in [1400., 930., 1120.] {
        win.simulate_resize(size(px(width), px(900.)));
        win.run_until_parked();
        let column = win.debug_bounds("markdown-column").unwrap();
        let body = text.find('窄').unwrap()..text.find("\n10.").unwrap();
        let rows = win.update(|_, cx| view.read(cx).reader.read(cx).range_rects(body));
        assert!(rows.len() > 2);
        for row in &rows {
            assert!((row.left() - rows[0].left()).abs() < px(0.5), "{rows:?}");
            assert!(
                row.right() <= column.right() + px(0.5),
                "{column:?} {rows:?}"
            );
        }
    }
}

#[gpui::test]
fn ordered_list_spacing_keeps_body_and_task_hit_positions(cx: &mut TestAppContext) {
    let raw = "\u{feff} 9.    甲\n10.    [ ] 检查\n 11. [x] 复核";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.run_until_parked();
    let (rows, tasks) = FRAME.with_borrow(|f| (f.list_rows.clone(), f.tasks.clone()));
    assert_eq!(rows.len(), 3);
    assert_eq!(tasks.len(), 2);
    assert_eq!(rows[0].2, rows[2].2);
    assert_eq!(rows[0].3, tasks[0].left());
    assert_eq!(tasks[0].left(), tasks[1].left());
    assert_eq!(rows[1].3, rows[2].3);
    for (i, body) in ["甲", "检查", "复核"].into_iter().enumerate() {
        let (_, row, _, x) = rows[i];
        win.simulate_click(point(x, row.center().y), Modifiers::default());
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).cursor(),
                raw.find(body).unwrap()
            )
        });
    }
    win.simulate_click(tasks[0].center(), Modifiers::default());
    assert_eq!(buffer(&view, win), raw.replace("[ ]", "[x]"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn alula_table_long_cell_keeps_body_size_and_wraps(cx: &mut TestAppContext) {
    let description = "点击文件名进入编辑，按 Esc 取消并返回原文。".repeat(10);
    let text = format!(
        "| 操作 | 默认入口 |\n| --- | --- |\n| 打开 | 短句 |\n| 打开 | {description} |\n| 关闭 | 完成 |\n\n尾段"
    );
    let (view, win, _repo) = note(cx, &text);
    let reference = text.find("打开").unwrap();
    let label = text.rfind("打开").unwrap();
    let start = text.find(&description).unwrap();
    let rects = |win: &mut VisualTestContext, range| {
        win.update(|_, cx| view.read(cx).reader.read(cx).range_rects(range))
    };
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        let short = rects(win, reference..reference + "打开".len())[0];
        let long = rects(win, label..label + "打开".len())[0];
        assert_eq!(
            short.size, long.size,
            "the label changed size next to long text"
        );
        let boxes = rects(win, start..start + description.len());
        let rows = FRAME.with_borrow(|f| f.tables.clone());
        let (row, edges) = &rows[2];
        assert!(boxes.len() > 2, "{boxes:?}");
        assert_eq!(row.size.height, short.size.height * boxes.len() as f32);
        assert_eq!(rows[3].0.top(), row.bottom());
        assert!(rows.iter().all(|(_, e)| e == edges));
        assert!(
            (edges[2] - row.right()).abs() <= px(0.5),
            "{row:?} {edges:?}"
        );
        for (i, b) in boxes.iter().enumerate() {
            assert_eq!(b.top(), row.top() + short.size.height * i as f32);
            assert!(
                b.left() > edges[1] && b.right() < edges[2],
                "{b:?} {edges:?}"
            );
        }
        boxes
    };
    let preview = check(win);
    click(win, "source-lock");
    assert_eq!(check(win), preview);
    win.simulate_resize(size(px(930.), px(900.)));
    let narrow = check(win);
    assert!(narrow.len() > preview.len());
    win.simulate_resize(size(px(1400.), px(900.)));
    let wide = check(win);
    assert_eq!(wide.len(), preview.len());
    for (a, b) in wide.iter().zip(preview) {
        assert!((a.size.width - b.size.width).abs() < px(0.5));
    }
    assert_eq!(buffer(&view, win), text);
}

#[gpui::test]
fn alula_table_wrapped_caret_edit_scroll_and_reopen(cx: &mut TestAppContext) {
    let long = "连续阅读".repeat(52);
    let text = format!(
        "| 入口 | 说明 |\n|---|---|\n| 帮助 | {long}<br>补充 |\n| 其他 | 结束 |\n\n{}",
        "后文\n".repeat(48)
    );
    let (view, win, repo) = note(cx, &text);
    let start = text.find(&long).unwrap();
    let rects = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            view.read(cx)
                .reader
                .read(cx)
                .range_rects(start..start + long.len())
        })
    };
    let cursor = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| view.read(cx).reader.read(cx).cursor())
    };
    let boxes = rects(win);
    assert!(boxes.len() >= 3);
    click(win, "source-lock");
    let at = |i: usize| point(boxes[i].left() + px(1.), boxes[i].center().y);
    win.simulate_click(at(1), Modifiers::default());
    let second = cursor(win);
    assert!((start + 1..start + long.len()).contains(&second));
    assert!(FRAME.with_borrow(|f| boxes[1].contains(&f.table_caret.unwrap().center())));
    win.simulate_keystrokes("up");
    assert_eq!(cursor(win), start);
    win.simulate_keystrokes("down down up");
    assert_eq!(cursor(win), second);
    win.simulate_keystrokes("left right");
    assert_eq!(cursor(win), second);
    win.simulate_input("新");
    let mut edited = text.clone();
    edited.insert(second, '新');
    assert_eq!(buffer(&view, win), edited);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), text);
    let blank = FRAME.with_borrow(|f| point(f.tables[1].1[1] - px(15.), at(2).y));
    win.simulate_click(blank, Modifiers::default());
    assert_eq!(cursor(win), text.find("帮助").unwrap() + "帮助".len());
    for dy in [-25., 25.] {
        win.simulate_event(ScrollWheelEvent {
            position: at(2),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        let y = FRAME.with_borrow(|f| f.tables[1].0.top());
        assert_eq!(y, boxes[0].top() + px(dy.min(0.)));
    }
    win.simulate_click(at(1), Modifiers::default());
    win.simulate_input("新");
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        edited
    );
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), edited);
    click(win, "markdown-toggle");
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    assert_eq!(buffer(&view, win), edited);
    assert_eq!(rects(win).len(), boxes.len());
}

#[gpui::test]
fn alula_table_wrapped_code_and_link_stay_in_their_columns(cx: &mut TestAppContext) {
    // The last word reaches the column edge. Neither padding space
    // around inline code should consume a visual row on its own.
    let code = "long_identifier_".repeat(7) + "name";
    let link = "查看说明".repeat(25);
    let text = format!(
        "| 示例 | 链接 |\n|:---:|---:|\n| `{code}`<br>尾注 | [{link}](https://example.org) |\n\n后文"
    );
    let (view, win, _repo) = note(cx, &text);
    let boxes = |word: &str, win: &mut VisualTestContext| {
        let at = text.find(word).unwrap();
        win.update(|_, cx| {
            view.read(cx)
                .reader
                .read(cx)
                .range_rects(at..at + word.len())
        })
    };
    let code_rects = boxes(&code, win);
    let link_rects = boxes(&link, win);
    let caption = boxes("尾注", win)[0];
    assert!(code_rects.len() > 1 && link_rects.len() > 1);
    assert_eq!(caption.top(), code_rects.last().unwrap().bottom());
    FRAME.with_borrow(|f| {
        let (_, edges) = &f.tables[1];
        assert_eq!(f.backgrounds.len(), code_rects.len());
        for ((_, b, _), r) in f.backgrounds.iter().zip(&code_rects) {
            assert!(b.contains(&r.center()) && b.right() < edges[1]);
            assert!((b.center().x - (edges[0] + edges[1]) * 0.5).abs() < px(1.));
        }
        for r in &link_rects {
            assert!(r.left() > edges[1] && (edges[2] - r.right() - px(10.)).abs() < px(1.));
        }
    });
    win.simulate_click(link_rects[1].center(), Modifiers::default());
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
    assert_eq!(buffer(&view, win), text);
}

#[gpui::test]
fn alula_table_drag_reflows_header_without_splitting_graphemes(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let cluster = "e\u{301}";
    let label = cluster.repeat(20);
    let text = format!("| {label} | 状态 |\n|---|---|\n| 甲 | 完成 |");
    let (view, win, _repo) = note(cx, &text);
    let rows = || FRAME.with_borrow(|f| f.tables.clone());
    let original = rows();
    let (header, edges) = &original[0];
    let start = point(edges[1], header.center().y);
    let narrow = point(edges[0] + px(72.), start.y);
    win.simulate_mouse_down(start, Left, Modifiers::default());
    win.simulate_mouse_move(narrow, Left, Modifiers::default());
    win.run_until_parked();
    let resized = rows();
    let (head, cols) = &resized[0];
    assert_eq!(cols[1], narrow.x);
    assert!(head.size.height > header.size.height);
    assert_eq!(resized[1].0.top(), head.bottom());
    assert_eq!(resized[1].1, *cols);
    win.update(|_, cx| {
        let input = view.read(cx).reader.read(cx);
        for (at, _) in text.match_indices(cluster) {
            let rects = input.range_rects(at..at + cluster.len());
            assert_eq!(rects.len(), 1);
            assert!(rects[0].right() < cols[1]);
        }
    });
    win.simulate_keystrokes("escape");
    win.simulate_mouse_up(narrow, Left, Modifiers::default());
    win.run_until_parked();
    assert_eq!(rows(), original);
    assert_eq!(buffer(&view, win), text);
}

#[gpui::test]
fn alula_table_auto_columns_fit_short_labels_and_long_values(cx: &mut TestAppContext) {
    let text = format!(
        "| 操作 | 说明 |\n|---|---|\n| 项目 | {} |\n\n结尾",
        "示例".repeat(120)
    );
    let (_view, _win, _repo) = note(cx, &text);
    FRAME.with_borrow(|f| {
        let (area, edges) = &f.tables[0];
        assert!(edges[1] - edges[0] >= px(72.));
        assert!(
            (edges[2] - area.right()).abs() < px(0.5),
            "{area:?} {edges:?}"
        );
        assert!(f.overflow.is_empty());
    });
}

#[gpui::test]
fn markdown_inline_paint_in_quote_and_projected_cells(cx: &mut TestAppContext) {
    let text = "> 前 **强调**、~~过期~~、`foo()`。\n\n|a|b|\n|---|---|\n|甲<br>``a`b``|<mark>重点</mark>|\n\n```rs\nlet a = 1;\n```";
    let (view, win, _repo) = note(cx, text);
    let mono = win.update(|_, cx| cx.theme().mono_font_family.clone());
    for edit in [false, true] {
        if edit {
            click(win, "source-lock");
            win.simulate_keystrokes("cmd-down");
            win.run_until_parked();
        }
        FRAME.with_borrow(|frame| {
            let run = |word: &str| {
                frame
                    .text_styles
                    .iter()
                    .find(|(range, _, _)| &text[range.clone()] == word)
                    .unwrap()
            };
            assert_eq!(run("强调").1.weight, FontWeight::BOLD);
            assert!(run("过期").2);
            assert_eq!(run("foo()").1.family, mono);
            assert_eq!(frame.backgrounds.len(), 3, "{:?}", frame.backgrounds);
            let area = |word: &str| {
                let i = text.find(word).unwrap();
                let (_, rect, color) = frame
                    .backgrounds
                    .iter()
                    .find(|(r, _, _)| r.contains(&i))
                    .unwrap();
                assert_ne!(*color, frame.paper);
                assert!(rect.size.width > px(6.) && rect.size.height > px(6.));
                rect
            };
            assert!(area("foo()").bottom() < area("重点").top());
            assert!(area("a`b").top() > area("重点").top());
            assert!(area("a`b").right() < area("重点").left());
        });
        assert_eq!(buffer(&view, win), text);
    }
}

#[gpui::test]
fn markdown_preview_task_click_checked_write(cx: &mut TestAppContext) {
    let original = "# 清单\n\n- [ ] 复核\n- [X] 已完成\n\n```\n- [ ] 字面量\n```";
    let (view, win, repo) = note(cx, original);
    let path = repo.path().join("writing.md");
    let task = || {
        FRAME.with_borrow(|f| {
            assert_eq!(f.tasks.len(), 2);
            f.tasks[0].center()
        })
    };
    win.simulate_click(task() + point(px(55.), px(0.)), Modifiers::default());
    win.simulate_keystrokes("a");
    assert_eq!(buffer(&view, win), original);
    let checked = original.replacen("[ ]", "[x]", 1);
    for expected in [checked.as_str(), original] {
        win.simulate_click(task(), Modifiers::default());
        poll_until(&view, win, |s| !s.busy);
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(buffer(&view, win), expected);
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(!s.tools.modified && !s.tools.editing && s.rendered.is_some());
        });
    }
    fs::write(&path, "另一份修改").unwrap();
    win.simulate_click(task(), Modifiers::default());
    poll_until(&view, win, |s| !s.busy);
    assert_eq!(fs::read_to_string(path).unwrap(), "另一份修改");
    win.update(|_, cx| assert!(view.read(cx).tools.disk.has_notice()));
}

#[gpui::test]
fn markdown_inline_shortcuts_preserve_selection_and_lock(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, "查看事项");
    win.simulate_keystrokes("cmd-e");
    for source in [false, true] {
        if source {
            click(win, "markdown-toggle");
        }
        win.simulate_keystrokes("cmd-a cmd-b");
        assert_eq!(buffer(&view, win), "**查看事项**");
        win.simulate_keystrokes("cmd-b cmd-i");
        assert_eq!(buffer(&view, win), "*查看事项*");
        win.simulate_keystrokes("cmd-i cmd-e");
        assert_eq!(buffer(&view, win), "`查看事项`");
        win.simulate_keystrokes("cmd-e cmd-k");
        assert_eq!(buffer(&view, win), "[查看事项](https://)");
        win.simulate_input("https://example.test");
        assert_eq!(buffer(&view, win), "[查看事项](https://example.test)");
        win.simulate_keystrokes("cmd-z cmd-z");
        assert_eq!(buffer(&view, win), "查看事项");
    }
    win.simulate_keystrokes("cmd-down cmd-e");
    win.update(|_, cx| assert!(!view.read(cx).tools.editing));
}

#[gpui::test]
fn markdown_inline_code_fences_and_empty_link(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, "get`id");
    win.simulate_keystrokes("cmd-e cmd-a cmd-e");
    assert_eq!(buffer(&view, win), "``get`id``");
    win.simulate_keystrokes("cmd-e");
    assert_eq!(buffer(&view, win), "get`id");
    win.simulate_keystrokes("cmd-down cmd-k");
    win.simulate_input("帮助");
    assert_eq!(buffer(&view, win), "get`id[帮助](https://)");
}

#[gpui::test]
fn markdown_github_alerts_reveal_markers_and_preserve_source(cx: &mut TestAppContext) {
    let names = ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"];
    let mut src = names
        .map(|name| format!("> [!{name}]\n> 带有 **强调** 的正文。\n\n"))
        .concat();
    src.push_str("> [!other]\n\n> [!TIP] 普通文字\n\n```md\n> [!WARNING]\n```\n");
    let (view, win, repo) = note(cx, &src);
    let alerts = || FRAME.with_borrow(|f| f.alerts.clone());
    let rendered = alerts();
    assert_eq!(rendered.len(), 5);
    for (i, (label, tint)) in rendered.iter().enumerate() {
        assert_eq!(label, names[i]);
        assert!(rendered[..i].iter().all(|(_, prev)| prev != tint));
    }
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up");
    win.run_until_parked();
    assert!(alerts()[0].0.contains("[!NOTE]"));
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    assert_eq!(alerts(), rendered);
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), src);
    click(win, "markdown-toggle");
    win.simulate_keystrokes("cmd-e");
    win.run_until_parked();
    assert_eq!(alerts(), rendered);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        src
    );
}

#[gpui::test]
fn markdown_preview_tasks_only_hit_the_checkbox_row_after_scroll(cx: &mut TestAppContext) {
    let original = format!(
        "{}- [ ] 任务<br>下一行\n- [x] 完成\n\n{}",
        "段落\n\n".repeat(22),
        "内容\n".repeat(35)
    );
    let (view, win, repo) = note(cx, &original);
    let area = win.debug_bounds("markdown-column").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -area.size.height * 0.95)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let tasks = FRAME.with_borrow(|f| f.tasks.clone());
    assert_eq!(tasks.len(), 2);
    let first = tasks[0];
    let single = tasks[1];
    assert_eq!(first.size.height, single.size.height);
    assert!(area.contains(&first.center()));
    let path = repo.path().join("writing.md");
    win.simulate_click(
        first.center() + point(px(0.), single.size.height),
        Modifiers::default(),
    );
    poll_until(&view, win, |s| !s.busy);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    win.simulate_click(first.center(), Modifiers::default());
    poll_until(&view, win, |s| !s.busy);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        original.replacen("[ ]", "[x]", 1)
    );
    FRAME.with_borrow(|f| assert!((f.tasks[0].top() - first.top()).abs() < px(1.)));
    win.simulate_keystrokes("cmd-e cmd-z");
    assert_eq!(buffer(&view, win), original);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy);
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[gpui::test]
fn markdown_preview_task_at_bom_keeps_bytes(cx: &mut TestAppContext) {
    let src = "\u{feff}- [x] 事项\r\n\r\n> 结束\r\n";
    let (view, win, repo) = note(cx, src);
    let pos = FRAME.with_borrow(|f| f.tasks.first().expect("first task").center());
    win.simulate_click(pos, Modifiers::default());
    poll_until(&view, win, |s| !s.busy);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        src.replace("[x]", "[ ]")
    );
}

// The source rope always contains the HTML. Check the actual hit rectangles
// of both angle brackets so an invisible or clipped tag cannot pass.
fn visible_tags(
    view: &Entity<Workspace>,
    win: &mut VisualTestContext,
    text: &str,
    expected: &[&str],
) {
    win.run_until_parked();
    win.update(|_, cx| {
        let r = view.read(cx).reader.read(cx);
        let mut visible = vec![];
        for (start, _) in text.match_indices('<') {
            let end = start + text[start..].find('>').unwrap() + 1;
            let open = !r.range_rects(start..start + 1).is_empty();
            let close = !r.range_rects(end - 1..end).is_empty();
            assert_eq!(open, close, "partial tag at {start}");
            if open {
                visible.push(&text[start..end]);
            }
        }
        assert_eq!(visible, expected, "cursor at byte {}", r.cursor());
    });
}

fn click_inline_text(
    view: &Entity<Workspace>,
    win: &mut VisualTestContext,
    text: &str,
    token: &str,
) {
    let end = text.find(token).unwrap() + token.len();
    let start = end - token.chars().next_back().unwrap().len_utf8();
    let rect = win.update(|_, cx| view.read(cx).reader.read(cx).range_rects(start..end)[0]);
    win.simulate_click(
        point(rect.left() + px(0.5), rect.center().y),
        Modifiers::default(),
    );
}

#[gpui::test]
fn markdown_html_pairs_follow_the_caret_through_both_edges(cx: &mut TestAppContext) {
    let raw = "前X<sup>24</sup>、H<sub>3</sub>O、末段";
    let (view, win, _repo) = note(cx, raw);
    visible_tags(&view, win, raw, &[]);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up right");
    visible_tags(&view, win, raw, &[]);
    for _ in 0..="<sup>24</sup>".len() {
        win.simulate_keystrokes("right");
        visible_tags(&view, win, raw, &["<sup>", "</sup>"]);
    }
    win.simulate_keystrokes("right");
    visible_tags(&view, win, raw, &[]);
    win.simulate_keystrokes("left");
    visible_tags(&view, win, raw, &["<sup>", "</sup>"]);
    click_inline_text(&view, win, raw, "3");
    visible_tags(&view, win, raw, &["<sub>", "</sub>"]);
    win.simulate_input("新");
    let edited = buffer(&view, win);
    assert_eq!(edited, raw.replace('3', "新3"));
    visible_tags(&view, win, &edited, &["<sub>", "</sub>"]);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
    click_inline_text(&view, win, raw, "末段");
    visible_tags(&view, win, raw, &[]);
    win.simulate_keystrokes("cmd-up right right");
    visible_tags(&view, win, raw, &["<sup>", "</sup>"]);
    click(win, "source-lock");
    visible_tags(&view, win, raw, &[]);
}

#[gpui::test]
fn markdown_html_pairs_nest_and_leave_adjacent_styles_alone(cx: &mut TestAppContext) {
    let raw = "前<SUP title='x'>AA<sub>2</sub>BB</SUP><u>旁边</u> <mark>亮点</mark> <code>xy</code> <b>bb</b><i>ii</i><s>ss</s> 末";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let check = |win: &mut VisualTestContext, token: &str, tags: &[&str]| {
        click_inline_text(&view, win, raw, token);
        visible_tags(&view, win, raw, tags);
    };
    check(win, "AA", &["<SUP title='x'>", "</SUP>"]);
    check(win, "2", &["<SUP title='x'>", "<sub>", "</sub>", "</SUP>"]);
    check(win, "BB", &["<SUP title='x'>", "</SUP>"]);
    check(win, "旁边", &["<u>", "</u>"]);
    check(win, "亮点", &["<mark>", "</mark>"]);
    check(win, "xy", &["<code>", "</code>"]);
    check(win, "bb", &["<b>", "</b>"]);
    check(win, "ii", &["<i>", "</i>"]);
    check(win, "ss", &["<s>", "</s>"]);
    check(win, "末", &[]);
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_ime_preedit_stays_clear_of_superscript_and_subscript(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let raw = "前🪶 X<sup>24</sup>、H<sub>3</sub>O、==重点==\n\n尾段";
    let (view, win, repo) = note(cx, raw);
    click(win, "source-lock");
    let reader = win.update(|_, cx| view.read(cx).reader.clone());
    let at = raw.find('4').unwrap();
    win.simulate_keystrokes(&format!(
        "cmd-up{}",
        " right".repeat(raw[..at].chars().count())
    ));
    win.run_until_parked();
    let left = win.update(|_, cx| {
        let r = reader.read(cx);
        assert_eq!(r.cursor(), at);
        r.range_rects(at - 1..at)[0].left()
    });
    for marked in ["d", "d's", "dan'shi", "d", "", "d's"] {
        win.update(|w, cx| {
            reader.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, marked, None, w, cx)
            })
        });
        win.run_until_parked();
        let mut text = raw.to_owned();
        text.insert_str(at, marked);
        assert_eq!(buffer(&view, win), text);
        visible_tags(&view, win, &text, &["<sup>", "</sup>"]);
        let end = at + marked.len();
        FRAME.with_borrow(|f| {
            assert!(
                f.scripts
                    .iter()
                    .all(|(span, _)| marked.is_empty() || span.end <= at || span.start >= end),
                "preedit {marked:?} painted again as script: {:?}",
                f.scripts
            );
            assert_eq!(
                f.preedit.first().cloned(),
                (!marked.is_empty()).then_some(at..end)
            );
            assert!(
                f.scripts
                    .iter()
                    .any(|(span, dy)| span.contains(&(at - 1)) && *dy < px(0.))
            );
            assert!(
                f.scripts
                    .iter()
                    .any(|(span, dy)| span.contains(&end) && *dy < px(0.))
            );
            assert!(
                f.scripts
                    .iter()
                    .any(|(span, dy)| &text[span.clone()] == "3" && *dy > px(0.))
            );
            assert!(
                f.backgrounds
                    .iter()
                    .any(|(span, _, _)| &text[span.clone()] == "重点")
            );
        });
        win.update(|_, cx| {
            let r = reader.read(cx);
            assert_eq!(r.range_rects(at - 1..at)[0].left(), left);
            if !marked.is_empty() {
                let bounds = r.range_rects(at..end)[0];
                assert!(bounds.size.width > px(2.));
                let before = r.range_rects(at - 1..at)[0];
                let after = r.range_rects(end..end + 1)[0];
                assert!(
                    (before.right() - bounds.left()).abs() < px(0.01),
                    "{before:?} {bounds:?}"
                );
                assert!(
                    (bounds.right() - after.left()).abs() < px(0.01),
                    "{bounds:?} {after:?}"
                );
            }
        });
    }
    win.update(|w, cx| reader.update(cx, |r, cx| r.replace_text_in_range(None, "但是", w, cx)));
    win.run_until_parked();
    let final_text = raw.replace("24", "2但是4");
    assert_eq!(buffer(&view, win), final_text);
    FRAME.with_borrow(|f| {
        assert!(
            f.scripts
                .iter()
                .any(|(span, _)| &final_text[span.clone()] == "2但是4")
        )
    });
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        final_text
    );
}

#[gpui::test]
fn markdown_ime_preedit_wraps_in_lists_without_exposing_neighboring_tags(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let prefix = format!("- {}X<sup>2</sup> H<sub>`3", "日期".repeat(40));
    let raw = format!("{prefix}`</sub>O");
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    let at = prefix.len();
    let index = prefix.encode_utf16().count();
    let reader = win.update(|_, cx| view.read(cx).reader.clone());
    win.update(|w, cx| {
        reader.update(cx, |r, cx| {
            r.replace_and_mark_text_in_range(Some(index..index), "d's", None, w, cx)
        })
    });
    for width in [930., 1400., 930.] {
        win.simulate_resize(size(px(width), px(900.)));
        win.run_until_parked();
        let text = buffer(&view, win);
        assert_eq!(text, format!("{prefix}d's`</sub>O"));
        FRAME.with_borrow(|f| {
            assert!(f.preedit.contains(&(at..at + 3)));
            assert!(
                f.scripts
                    .iter()
                    .all(|(span, _)| span.end <= at || span.start >= at + 3)
            );
            assert!(
                f.scripts
                    .iter()
                    .any(|(span, dy)| &text[span.clone()] == "3" && *dy > px(0.))
            );
        });
        win.update(|_, cx| {
            let r = reader.read(cx);
            assert!(r.range_rects(0..at).len() >= 2);
            let tag = text.find("<sup>").unwrap();
            assert!(r.range_rects(tag..tag + 5).is_empty());
            let end = r.range_rects(at..at + 3).pop().unwrap();
            let caret = r.caret_bounds().unwrap();
            assert!(
                (end.right() - caret.left()).abs() < px(2.),
                "{end:?} {caret:?}"
            );
        });
    }
    win.update(|w, cx| {
        reader.update(cx, |r, cx| {
            r.replace_and_mark_text_in_range(None, "", None, w, cx)
        })
    });
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw);
}

fn markdown_context(win: &mut VisualTestContext, at: Point<Pixels>) {
    win.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    win.run_until_parked();
    let popup = win.debug_bounds("bounded-menu").expect("Markdown actions");
    let pane = win.debug_bounds("markdown-editor").unwrap();
    assert!(popup.top() >= pane.top() && popup.bottom() <= pane.bottom());
}

#[gpui::test]
fn markdown_context_formats_selection_and_preserves_clipboard_actions(cx: &mut TestAppContext) {
    let raw = "> 引用\n\n正文";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let word = |win: &mut VisualTestContext, needle: &str| {
        win.run_until_parked();
        win.update(|_, cx| {
            let r = view.read(cx).reader.read(cx);
            let start = r.value().find(needle).unwrap();
            r.range_rects(start..start + needle.len())[0].center()
        })
    };
    let quote = word(win, "引用");
    markdown_context(win, quote);
    assert!(win.debug_bounds("block-copy").is_some());
    assert!(win.debug_bounds("加粗").is_none());
    win.simulate_keystrokes("escape");
    for (label, expected) in [
        ("加粗", "**正文**"),
        ("斜体", "*正文*"),
        ("行内代码", "`正文`"),
        ("高亮", "==正文=="),
        ("删除线", "~~正文~~"),
        ("链接", "[正文](https://)"),
    ] {
        win.simulate_keystrokes("cmd-down shift-left shift-left");
        let pos = word(win, "正文");
        markdown_context(win, pos);
        click(win, label);
        assert_eq!(buffer(&view, win), raw.replace("正文", expected));
        if label != "链接" {
            let pos = word(win, "正文");
            markdown_context(win, pos);
            click(win, label);
            assert_eq!(buffer(&view, win), raw);
            win.simulate_keystrokes("cmd-z");
        }
        win.simulate_keystrokes("cmd-z");
        assert_eq!(buffer(&view, win), raw);
    }
    win.simulate_keystrokes("cmd-down shift-left shift-left");
    let pos = word(win, "正文");
    markdown_context(win, pos);
    click(win, "md-cut");
    win.run_until_parked();
    assert_eq!(buffer(&view, win), "> 引用\n\n");
    markdown_context(win, pos);
    click(win, "md-paste");
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_context_targets_gfm_and_merged_cells(cx: &mut TestAppContext) {
    let raw = "| 甲 | 乙 |\n| --- | --- |\n| 丙 | 丁 |\n\n尾段";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    let cell = |col: usize| {
        FRAME.with_borrow(|f| {
            let (rect, edges) = &f.tables[1];
            point((edges[col] + edges[col + 1]) * 0.5, rect.center().y)
        })
    };
    markdown_context(win, cell(1));
    click(win, "table-cell-right");
    assert_eq!(
        buffer(&view, win),
        raw.replace('丁', "<!--alula:align=right-->丁")
    );
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    markdown_context(win, cell(1));
    click(win, "table-select-row");
    win.run_until_parked();
    assert!(win.debug_bounds("table-selection-1x2").is_some());
    markdown_context(win, cell(0));
    click(win, "table-merge");
    win.run_until_parked();
    let merged = buffer(&view, win);
    assert!(merged.contains("colspan=\"2\""));
    let hit = FRAME.with_borrow(|f| f.merged_cells[2].center());
    markdown_context(win, hit);
    click(win, "table-split");
    win.run_until_parked();
    let split = buffer(&view, win);
    assert!(!split.contains("colspan=\"2\"") && split.contains("丙<br>丁"));
    win.update(|w, cx| {
        let cell = view.read(cx).tools.controls.cell_input().unwrap();
        assert!(
            cell.focus_handle(cx).is_focused(w),
            "focus follows the new cell"
        );
    });
    win.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_slash_keyboard_click_cancel_and_literal_paths(cx: &mut TestAppContext) {
    let raw = "前文\n\n尾段";
    let (view, win, repo) = note(cx, raw);
    click(win, "source-lock");
    let open = |win: &mut VisualTestContext| {
        win.simulate_keystrokes("cmd-up down home /");
        win.run_until_parked();
        let menu = win.debug_bounds("markdown-slash").expect("slash commands");
        let pane = win.debug_bounds("markdown-editor").unwrap();
        assert!(menu.top() >= pane.top() && menu.bottom() <= pane.bottom());
    };
    open(win);
    win.simulate_keystrokes("escape");
    assert_eq!(buffer(&view, win), raw);
    open(win);
    win.simulate_keystrokes("down enter");
    win.simulate_input("标题");
    assert_eq!(buffer(&view, win), "前文\n\n## 标题\n\n尾段");
    win.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(buffer(&view, win), raw);
    open(win);
    click(win, "表格");
    win.run_until_parked();
    assert_eq!(FRAME.with_borrow(|f| f.tables.len()), 3);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
    open(win);
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("usr".into())));
    win.simulate_keystrokes("cmd-v");
    assert_eq!(buffer(&view, win), "前文\n/usr\n尾段");
    win.simulate_keystrokes("cmd-up down home shift-end backspace");
    assert_eq!(buffer(&view, win), raw);
    open(win);
    win.simulate_input("usr/bin");
    assert_eq!(buffer(&view, win), "前文\n/usr/bin\n尾段");
    win.simulate_keystrokes("cmd-down /");
    assert_eq!(buffer(&view, win), "前文\n/usr/bin\n尾段/");
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        buffer(&view, win)
    );
}

#[gpui::test]
fn markdown_context_moves_paste_target_outside_selected_html_text(cx: &mut TestAppContext) {
    let raw = "<table><tr><td colspan=\"2\">开头正文</td></tr></table>\n\n尾段";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.run_until_parked();
    let cell = FRAME.with_borrow(|f| f.merged_cells[0]);
    win.simulate_click(cell.center(), Modifiers::default());
    win.simulate_keystrokes("home right right shift-home");
    let selected = |win: &mut VisualTestContext| {
        win.update(|_, cx| {
            let r = view.read(cx).tools.controls.cell_input().unwrap().read(cx);
            r.value()[r.code_selection()].to_owned()
        })
    };
    assert_eq!(selected(win), "开头");
    markdown_context(win, point(cell.left() + px(12.), cell.center().y));
    assert_eq!(selected(win), "开头");
    win.simulate_keystrokes("escape");
    markdown_context(win, point(cell.right() - px(10.), cell.center().y));
    assert_eq!(selected(win), "");
    win.simulate_keystrokes("escape");
    win.simulate_input("结尾");
    assert_eq!(buffer(&view, win), raw.replace("正文", "正文结尾"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_slash_skips_fences_and_source_and_closes_cleanly(cx: &mut TestAppContext) {
    let raw = "```rust\n\n```\n\n正文\n\n";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up down home /");
    assert_eq!(buffer(&view, win), raw.replacen("\n\n", "\n/\n", 1));
    win.simulate_keystrokes("cmd-z");
    click(win, "markdown-toggle");
    win.simulate_keystrokes("cmd-down /");
    assert_eq!(buffer(&view, win), format!("{raw}/"));
    win.simulate_keystrokes("cmd-z");
    click(win, "markdown-toggle");
    win.simulate_resize(size(px(980.), px(540.)));
    win.simulate_keystrokes("cmd-down /");
    win.run_until_parked();
    let menu = win.debug_bounds("markdown-slash").unwrap();
    let pane = win.debug_bounds("markdown-editor").unwrap();
    assert!(menu.top() >= pane.top() && menu.bottom() <= pane.bottom());
    win.simulate_event(ScrollWheelEvent {
        position: menu.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-1800.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(menu.contains(&win.debug_bounds("目录").unwrap().center()));
    click(win, "目录");
    assert_eq!(buffer(&view, win), format!("{raw}[TOC]"));
    win.simulate_keystrokes("cmd-z cmd-down / up enter");
    assert_eq!(buffer(&view, win), format!("{raw}[TOC]"));
    win.simulate_keystrokes("cmd-z cmd-down /");
    win.run_until_parked();
    let outside = point(pane.right() - px(30.), pane.bottom() - px(30.));
    win.simulate_click(outside, Modifiers::default());
    win.simulate_keystrokes("cmd-down enter");
    assert_eq!(buffer(&view, win), format!("{raw}\n"));
    win.simulate_keystrokes("cmd-z cmd-down /");
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down /");
    win.run_until_parked();
    click(win, "数学公式");
    win.simulate_input("a+b");
    assert_eq!(buffer(&view, win), format!("{raw}$$\na+b\n$$"));
}

#[gpui::test]
fn markdown_context_select_all_ending_in_table_keeps_text_actions(cx: &mut TestAppContext) {
    let raw = "> 引用\n\n| 表头 |\n| --- |\n| 内容 |";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.run_until_parked();
    let at = win
        .update(|_, cx| view.read(cx).reader.read(cx).range_rects(2.."> 引用".len())[0].center());
    markdown_context(win, at);
    assert!(win.debug_bounds("table-merge").is_none());
    click(win, "加粗");
    assert_eq!(buffer(&view, win), raw.replace("引用", "**引用**"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_slash_filter_confirm_undo_and_paths(cx: &mut TestAppContext) {
    let raw = "前文\n\n";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    for (alias, template) in [
        ("h4", "#### "),
        ("h6", "###### "),
        ("五级标题", "##### "),
        ("链接", "[链接文字](https://)"),
        ("warning", "> [!WARNING]\n> "),
        ("wiki", "[[文档名]]"),
        ("footnote", "[^1]\n\n[^1]: 脚注内容"),
        ("definition", "术语\n: 释义"),
        ("link", "[链接文字](https://)"),
        (
            "flow",
            "```flowchart\nflowchart TD\nA[开始] --> B[结束]\n```",
        ),
    ] {
        win.simulate_keystrokes("cmd-down /");
        win.simulate_input(alias);
        assert_eq!(buffer(&view, win), raw, "{alias}");
        win.simulate_keystrokes("enter");
        assert_eq!(buffer(&view, win), format!("{raw}{template}"), "{alias}");
        win.simulate_keystrokes("cmd-z");
        assert_eq!(buffer(&view, win), raw);
    }
    win.simulate_keystrokes("cmd-down / h 5 backspace 4 tab");
    win.simulate_input("标题");
    assert_eq!(buffer(&view, win), format!("{raw}#### 标题"));
    win.simulate_keystrokes("cmd-z cmd-z cmd-down /");
    win.simulate_input("img");
    win.simulate_keystrokes("enter");
    win.update(|_, cx| assert!(view.read(cx).tools.image_prompt.is_some()));
    win.simulate_keystrokes("escape cmd-down /");
    win.simulate_input("table");
    win.simulate_keystrokes("escape");
    assert_eq!(buffer(&view, win), raw);
    win.simulate_keystrokes("cmd-down /");
    win.simulate_input("code/tools");
    assert_eq!(buffer(&view, win), format!("{raw}/code/tools"));
}

#[gpui::test]
fn markdown_slash_filtered_mouse_inline_and_long_list(cx: &mut TestAppContext) {
    let raw = "正文\n\n";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_resize(size(px(960.), px(540.)));
    win.simulate_keystrokes("cmd-down / end");
    win.run_until_parked();
    let menu = win.debug_bounds("markdown-slash").unwrap();
    assert!(menu.contains(&win.debug_bounds("目录").unwrap().center()));
    win.simulate_keystrokes("home pagedown pageup");
    win.simulate_input("graphviz");
    win.run_until_parked();
    let hit = win.debug_bounds("Graphviz 图").unwrap();
    assert!(
        win.debug_bounds("markdown-slash")
            .unwrap()
            .contains(&hit.center())
    );
    click(win, "Graphviz 图");
    assert!(buffer(&view, win).contains("```dot\ndigraph { A -> B }"));
    win.simulate_keystrokes("cmd-z cmd-down /");
    win.simulate_input("bold");
    win.simulate_keystrokes("enter");
    win.simulate_input("重点");
    assert_eq!(buffer(&view, win), format!("{raw}**重点**"));
    win.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_slash_ime_composition_commit_and_literal_path(cx: &mut TestAppContext) {
    use gpui::{Entity, EntityInputHandler};
    use gpui_component::{WindowExt, input::InputState};
    let raw = "前文🪶\n\n";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let open = |win: &mut VisualTestContext| {
        win.simulate_keystrokes("cmd-down /");
        win.run_until_parked();
        win.update(|w, cx| {
            let input = w.focused_input(cx).unwrap();
            assert_ne!(input, view.read(cx).reader);
            input
        })
    };
    let compose =
        |win: &mut VisualTestContext, input: &Entity<InputState>, text: &str, commit: bool| {
            win.update(|w, cx| {
                input.update(cx, |r, cx| {
                    if commit {
                        r.replace_text_in_range(None, text, w, cx)
                    } else {
                        r.replace_and_mark_text_in_range(None, text, None, w, cx)
                    }
                })
            });
            win.run_until_parked();
        };
    let input = open(win);
    for word in ["ta", "table", "", "biao'ge"] {
        compose(win, &input, word, false);
        assert_eq!(buffer(&view, win), raw);
        win.update(|_, cx| assert!(!view.read(cx).tools.modified));
        if word == "table" {
            assert!(win.debug_bounds("slash-first-table").is_some());
        }
    }
    win.simulate_keystrokes("enter");
    assert_eq!(buffer(&view, win), raw);
    compose(win, &input, "表格", true);
    assert_eq!(buffer(&view, win), raw);
    win.simulate_keystrokes("enter");
    assert!(buffer(&view, win).contains("| --- |"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
    let input = open(win);
    compose(win, &input, "li", false);
    compose(win, &input, "link", true);
    win.simulate_keystrokes("tab");
    assert_eq!(buffer(&view, win), format!("{raw}[链接文字](https://)"));
    win.simulate_keystrokes("cmd-z");
    let input = open(win);
    compose(win, &input, "lu'jing", false);
    compose(win, &input, "路径/资料", true);
    assert_eq!(buffer(&view, win), format!("{raw}/路径/资料"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
    let input = open(win);
    compose(win, &input, "ta", false);
    compose(win, &input, "", false);
    win.simulate_keystrokes("escape");
    assert_eq!(buffer(&view, win), raw);
    win.update(|w, cx| assert!(view.read(cx).reader.read(cx).focus_handle(cx).is_focused(w)));
}
