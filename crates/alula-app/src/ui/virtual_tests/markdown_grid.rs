use super::{markdown_editing::note, *};
use crate::ui::live_markdown::{BLOCKS, FRAME};
use gpui::{ClipboardItem, Entity, VisualTestContext};

const GRID: &str = "| 产品 | 地区 |\n| :--- | ---: |\n| 甲 | 乙 |\n| 丙 | 丁 |\n\n后文";

fn focus(win: &mut VisualTestContext, row: usize, col: usize) {
    win.run_until_parked();
    let p = FRAME.with_borrow(|f| {
        let (area, edges) = &f.tables[row];
        point(edges[col] + px(25.), area.center().y)
    });
    win.simulate_click(p, Modifiers::default());
    win.run_until_parked();
    assert!(FRAME.with_borrow(|f| f.focused_cell.unwrap().contains(&p)));
}

fn paste(win: &mut VisualTestContext, value: &str) {
    win.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned())));
    win.simulate_keystrokes("cmd-v");
    win.run_until_parked();
}

fn buffer(view: &Entity<Workspace>, win: &mut VisualTestContext) -> String {
    win.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
}

// GPUI can retain debug selector bounds across frames. Count highlights on a fresh paint.
fn painted_selection(view: &Entity<Workspace>, win: &mut VisualTestContext) -> usize {
    BLOCKS.take();
    win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    win.run_until_parked();
    assert_eq!(FRAME.with_borrow(|f| f.tables.len()), 3);
    BLOCKS.take().selected_cells
}

fn click_merge(win: &mut VisualTestContext) {
    win.run_until_parked();
    click(win, "block-handle");
    win.run_until_parked();
    let menu = win.debug_bounds("bounded-menu").unwrap();
    assert!(
        menu.contains(
            &win.debug_bounds("table-merge")
                .expect("merge cells")
                .center()
        )
    );
    click(win, "table-merge");
    win.run_until_parked();
    for id in [
        "table-confirm-card",
        "table-merge-notice",
        "table-confirm-merge",
    ] {
        assert!(
            win.debug_bounds(id).is_none(),
            "unexpected merge prompt: {id}"
        );
    }
}

#[gpui::test]
fn grid_merge_one_click_requires_multiple_cells(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, GRID);
    click(win, "source-lock");
    win.simulate_resize(size(px(980.), px(470.)));
    focus(win, 1, 0);
    click_merge(win);
    win.simulate_keystrokes("escape");
    assert_eq!(buffer(&view, win), GRID);
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-right");
    click_merge(win);
    let merged = buffer(&view, win);
    assert!(
        merged.contains("colspan=\"2\"") && merged.contains("甲<br>乙"),
        "{merged}"
    );
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.toast.is_none());
        let input = s.tools.controls.cell_input().expect("editable after merge");
        assert!(input.read(cx).focus_handle(cx).is_focused(w));
    });
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), GRID);
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-down");
    click_merge(win);
    let value = buffer(&view, win);
    assert!(
        value.contains("rowspan=\"2\"") && !value.contains("colspan="),
        "{value}"
    );
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), GRID);
    focus(win, 0, 1);
    click(win, "block-handle");
    click(win, "table-select-row");
    click_merge(win);
    let header = buffer(&view, win);
    assert!(header.contains("colspan=\"2\"") && header.contains("产品<br>地区"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), GRID);
}

#[gpui::test]
fn grid_delete_scroll_away_dismisses_confirmation(cx: &mut TestAppContext) {
    let raw = format!("{GRID}\n\n{}", "后文\n".repeat(70));
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-right");
    click(win, "block-handle");
    click(win, "table-delete");
    win.run_until_parked();
    assert!(win.debug_bounds("table-confirm-delete").is_some());
    assert_eq!(buffer(&view, win), raw);
    let area = win.debug_bounds("markdown-live").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -area.size.height)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(FRAME.with_borrow(|f| f.tables.is_empty()));
    win.simulate_keystrokes("enter");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn grid_merge_unsupported_table_preserves_content(cx: &mut TestAppContext) {
    let raw = "> | 产品 | 地区 |\n> | --- | --- |\n> | 甲 | 乙 |\n> | 丙 | 丁 |";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-right");
    click_merge(win);
    assert!(win.debug_bounds("feedback-toast").is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.toast.as_ref().is_some_and(|(_, _, warning)| *warning));
        assert!(!s.tools.modified);
    });
    assert!(painted_selection(&view, win) >= 2);
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn grid_merge_reverse_drag_undo_and_reopen(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::figures::DRAWN_FIGURES;
    use gpui::MouseButton::Left;
    let raw = format!("上文\n\n{GRID}");
    let (view, win, repo) = note(cx, &raw);
    click(win, "source-lock");
    win.run_until_parked();
    let at = |row: usize, col: usize| {
        FRAME.with_borrow(|f| {
            let (rect, edges) = &f.tables[row];
            point(edges[col] + px(22.), rect.center().y)
        })
    };
    let (start, end) = (at(2, 1), at(1, 0));
    win.simulate_mouse_down(start, Left, Modifiers::default());
    win.simulate_mouse_move(end, Left, Modifiers::default());
    win.simulate_mouse_up(end, Left, Modifiers::default());
    assert!(painted_selection(&view, win) >= 4);
    click_merge(win);
    assert!(win.debug_bounds("feedback-toast").is_none());
    let merged = buffer(&view, win);
    assert!(
        merged.starts_with("上文\n\n<table>") && merged.ends_with("</table>\n\n后文"),
        "{merged}"
    );
    assert!(merged.contains("rowspan=\"2\"") && merged.contains("colspan=\"2\""));
    assert!(merged.contains("甲<br>乙<br>丙<br>丁"), "{merged}");
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
    assert_eq!(painted_selection(&view, win), 0);
    win.simulate_keystrokes("shift-cmd-z");
    assert_eq!(buffer(&view, win), merged);
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), merged);
    click(win, "markdown-toggle");
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        merged
    );
    click(win, "close-tab-0");
    DRAWN_FIGURES.take();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    assert_eq!(buffer(&view, win), merged);
    assert!(
        DRAWN_FIGURES
            .take()
            .contains(&merged.find("<table>").unwrap())
    );
}

#[gpui::test]
fn grid_paste_grows_undo_save_reload(cx: &mut TestAppContext) {
    let (view, win, repo) = note(cx, GRID);
    click(win, "source-lock");
    focus(win, 2, 1);
    paste(win, "茶\t杭|州\r\n果\t上海\r\n");
    let expected = "| 产品 | 地区 |  |\n| :--- | ---: | --- |\n| 甲 | 乙 |  |\n| 丙 | 茶 | 杭\\|州 |\n|  | 果 | 上海 |\n\n后文";
    assert_eq!(buffer(&view, win), expected);
    FRAME.with_borrow(|f| {
        assert_eq!(f.tables.len(), 4);
        assert_eq!(f.tables[3].1.len(), 4);
        assert!(
            f.focused_cell
                .unwrap()
                .contains(&f.table_caret.unwrap().center())
        );
    });
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), GRID);
    win.simulate_keystrokes("shift-cmd-z cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        expected
    );
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    assert_eq!(buffer(&view, win), expected);
    assert_eq!(FRAME.with_borrow(|f| f.tables.len()), 4);
}

#[gpui::test]
fn grid_paste_reverse_and_column_roundtrip(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, GRID);
    click(win, "source-lock");
    focus(win, 2, 1);
    win.simulate_keystrokes("shift-up shift-left");
    assert!(win.debug_bounds("table-selection-2x2").is_some());
    assert!(painted_selection(&view, win) >= 4);
    paste(win, "茶\t杭州\n果\t上海");
    assert_eq!(
        buffer(&view, win),
        GRID.replace("甲 | 乙", "茶 | 杭州")
            .replace("丙 | 丁", "果 | 上海")
    );
    assert_eq!(painted_selection(&view, win), 0);
    win.simulate_keystrokes("cmd-z");
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-down cmd-c");
    focus(win, 1, 1);
    win.simulate_keystrokes("cmd-v");
    assert_eq!(
        buffer(&view, win),
        GRID.replace('乙', "甲").replace('丁', "丙")
    );
    win.simulate_keystrokes("cmd-z");
    focus(win, 1, 1);
    win.simulate_keystrokes("shift-down");
    paste(win, "新");
    assert_eq!(buffer(&view, win), GRID.replace(['乙', '丁'], "新"));
    win.simulate_keystrokes("cmd-z");
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-down");
    assert!(win.debug_bounds("table-selection-2x1").is_some());
    let area = win.debug_bounds("markdown-live").unwrap();
    let blank = area.center();
    win.simulate_click(blank, Modifiers::default());
    win.run_until_parked();
    assert_eq!(painted_selection(&view, win), 0);
    assert!(FRAME.with_borrow(|f| f.focused_cell.is_none()));
    assert_eq!(buffer(&view, win), GRID);
}

#[gpui::test]
fn grid_nested_actions_restore_containers(cx: &mut TestAppContext) {
    let raw = "> 说明\n>\n> | 项 | 值 |\n> | --- | --- |\n> | 甲 | 乙 |\n>\n> 尾\n\n- 事项\n\n  | 名 | 数 |\n  | --- | --- |\n  | 丙 | 丁 |\n\n- 后项";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    focus(win, 1, 1);
    win.simulate_keystrokes("tab");
    assert_eq!(
        buffer(&view, win),
        raw.replace("> | 甲 | 乙 |", "> | 甲 | 乙 |\n> |  |  |")
    );
    win.simulate_keystrokes("cmd-z");
    focus(win, 1, 0);
    click(win, "block-handle");
    click(win, "table-row-after");
    assert_eq!(
        buffer(&view, win),
        raw.replace("> | 甲 | 乙 |", "> | 甲 | 乙 |\n> |  |  |")
    );
    win.simulate_keystrokes("cmd-z");
    focus(win, 2, 0);
    for (key, target) in [("tab", '数'), ("tab", '丙'), ("shift-tab", '数')] {
        win.simulate_keystrokes(key);
        win.run_until_parked();
        assert_eq!(buffer(&view, win), raw);
        let cursor = win.update(|_, cx| view.read(cx).reader.read(cx).cursor());
        assert_eq!(cursor, raw.find(target).unwrap());
        FRAME.with_borrow(|f| {
            assert!(
                f.focused_cell
                    .unwrap()
                    .contains(&f.table_caret.unwrap().center())
            );
        });
    }
    focus(win, 3, 0);
    paste(win, "茶\t15\n果\t25");
    assert_eq!(
        buffer(&view, win),
        raw.replace("丙 | 丁", "茶 | 15 |\n  | 果 | 25")
    );
    win.simulate_keystrokes("cmd-z");
    focus(win, 3, 1);
    click(win, "block-handle");
    click(win, "table-delete");
    click(win, "table-confirm-delete");
    assert_eq!(
        buffer(&view, win),
        raw.replace("  | 名 | 数 |\n  | --- | --- |\n  | 丙 | 丁 |", "")
    );
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn grid_merged_html_click_and_edit(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::figures::{DRAWN_FIGURES, FIGURE_BOUNDS};
    let text = "前文\n\n<table>\n<tr><th rowspan=\"2\">月份</th><th colspan=\"2\">销售</th></tr>\n<tr><td>茶</td><td>果</td></tr>\n</table>\n\n后文";
    let (view, win, _repo) = note(cx, text);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up");
    FIGURE_BOUNDS.take();
    DRAWN_FIGURES.take();
    win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    win.run_until_parked();
    assert!(
        DRAWN_FIGURES
            .take()
            .contains(&text.find("<table>").unwrap())
    );
    let (table, clip) = FIGURE_BOUNDS.take().pop().unwrap();
    assert!(clip.contains(&table.center()));
    let p = table.origin + point(px(20.), px(18.));
    win.simulate_click(p, Modifiers::default());
    win.run_until_parked();
    assert!(
        win.debug_bounds("merged-cell-editor")
            .expect("inline editor")
            .contains(&p)
    );
    assert_eq!(buffer(&view, win), text);
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("月份<&>");
    win.simulate_keystrokes("tab");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("销售额");
    win.simulate_keystrokes("tab");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("茶叶");
    let edited = text
        .replace("月份", "月份&lt;&amp;&gt;")
        .replace("销售", "销售额")
        .replace("茶", "茶叶");
    assert_eq!(buffer(&view, win), edited);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), edited.replace("茶叶", "茶"));
    win.simulate_keystrokes("shift-cmd-z");
    assert_eq!(buffer(&view, win), edited);
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), edited);
}

#[gpui::test]
fn grid_merged_edit_split_undo_save_and_reopen(cx: &mut TestAppContext) {
    let (view, win, repo) = note(cx, GRID);
    click(win, "source-lock");
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-right shift-down");
    click_merge(win);
    let merged = buffer(&view, win);
    assert!(merged.contains("甲<br>乙<br>丙<br>丁"));
    assert!(
        win.debug_bounds("merged-cell-editor").is_some(),
        "merged cell should remain editable"
    );
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("合计");
    let edited = merged.replace("甲<br>乙<br>丙<br>丁", "合计");
    assert_eq!(buffer(&view, win), edited);
    click(win, "block-handle");
    click(win, "table-split");
    win.run_until_parked();
    let split = buffer(&view, win);
    assert!(!split.contains("rowspan=\"2\"") && !split.contains("colspan=\"2\""));
    assert!(split.contains(">合计</td>") && split.ends_with("</table>\n\n后文"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), edited);
    win.simulate_keystrokes("shift-cmd-z");
    assert_eq!(buffer(&view, win), split);
    win.simulate_keystrokes("tab");
    win.simulate_input("华东");
    let saved = buffer(&view, win);
    assert!(
        saved.contains(">华东</td>") && saved.contains(">合计</td>"),
        "{saved}"
    );
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        saved
    );
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    click(win, "source-lock");
    win.run_until_parked();
    assert_eq!(buffer(&view, win), saved);
    assert!(win.debug_bounds("merged-cell-editor").is_some());
}

fn merged_bounds(win: &mut VisualTestContext, index: usize) -> gpui::Bounds<gpui::Pixels> {
    win.run_until_parked();
    FRAME.with_borrow(|frame| frame.merged_cells[index])
}

#[gpui::test]
fn grid_merged_repeat_drag_and_split(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let raw = "上文\n\n<table>\n<tr><th colspan=\"2\">产品</th></tr>\n<tr><td>甲</td><td>乙</td></tr>\n<tr><td>丙</td><td>丁</td></tr>\n</table>\n\n后文";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let first = merged_bounds(win, 1).center();
    let last = merged_bounds(win, 4).center();
    win.simulate_mouse_down(last, Left, Modifiers::default());
    win.simulate_mouse_move(first, Left, Modifiers::default());
    win.simulate_mouse_up(first, Left, Modifiers::default());
    click_merge(win);
    win.update(|_, cx| assert!(view.read(cx).toast.is_none()));
    let merged = buffer(&view, win);
    assert!(merged.contains("甲<br>乙<br>丙<br>丁"), "{merged}");
    let b = merged_bounds(win, 1);
    assert!(b.contains(&first) && b.contains(&last));
    click(win, "block-handle");
    click(win, "table-split");
    win.run_until_parked();
    let split = buffer(&view, win);
    assert!(
        split.contains("甲<br>乙<br>丙<br>丁</td><td></td>"),
        "{split}"
    );
    assert!(split.contains("colspan=\"2\">产品"));
    let last = merged_bounds(win, 4).center();
    win.simulate_click(last, Modifiers::default());
    win.simulate_input("新格");
    win.simulate_keystrokes("shift-tab");
    win.simulate_input("左格");
    win.simulate_keystrokes("shift-right");
    click_merge(win);
    let merged = buffer(&view, win);
    assert!(merged.contains("左格<br>新格"), "{merged}");
    win.simulate_keystrokes("escape");
    win.simulate_input("段落");
    assert_eq!(
        buffer(&view, win),
        merged.replace("</table>\n\n", "</table>\n段落\n")
    );
}

#[gpui::test]
fn grid_merged_scroll_and_type_in_long_note(cx: &mut TestAppContext) {
    let mut raw = "前文\n\n<table>\n<tr><th colspan=\"2\">账单</th></tr>".to_owned();
    for i in 0..48 {
        raw.push_str(&format!("\n<tr><td>行{i}</td><td>费用{i}</td></tr>"));
    }
    raw.push_str("\n</table>\n\n");
    raw.push_str(&"后文。\n".repeat(3500));
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    win.simulate_resize(size(px(1020.), px(540.)));
    poll_until(&view, win, |s| s.tools.live_task.is_none());
    win.simulate_keystrokes("cmd-up");
    win.run_until_parked();
    let area = win.debug_bounds("markdown-live").unwrap();
    for _ in 0..2 {
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), -area.size.height * 0.8)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    }
    let (index, target) = FRAME.with_borrow(|f| {
        f.merged_cells
            .iter()
            .copied()
            .enumerate()
            .find(|(i, b)| {
                *i > 4 && i % 2 == 1 && area.contains(&b.center()) && b.top() > area.top() + px(35.)
            })
            .expect("visible body cell")
    });
    win.simulate_click(target.center(), Modifiers::default());
    win.run_until_parked();
    let overlay = win
        .debug_bounds("merged-cell-editor")
        .expect("visible after scroll");
    assert!(overlay.contains(&target.center()), "{target:?} {overlay:?}");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("水");
    win.simulate_input("电");
    win.simulate_input("费");
    poll_until(&view, win, |s| s.tools.live_task.is_none());
    let result = buffer(&view, win);
    assert!(
        result == raw.replace(&format!("行{}</td>", (index - 1) / 2), "水电费</td>"),
        "lost or misdirected input"
    );
    assert!(
        win.debug_bounds("merged-cell-editor")
            .unwrap()
            .contains(&target.center())
    );
    win.simulate_resize(size(px(880.), px(600.)));
    let cell = merged_bounds(win, index);
    assert!(
        win.debug_bounds("merged-cell-editor")
            .unwrap()
            .contains(&cell.center())
    );
}

#[gpui::test]
fn grid_merged_ime_and_row_commands(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let raw = "开头\n\n<table>\n<tr><th colspan=\"2\">单价</th></tr>\n<tr><td>甲</td><td>乙</td></tr>\n</table>\n\n后文";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let first = merged_bounds(win, 0).center();
    win.simulate_click(first, Modifiers::default());
    win.run_until_parked();
    win.simulate_keystrokes("cmd-a");
    let field = win.update(|w, cx| {
        let field = view.read(cx).tools.controls.cell_input().unwrap().clone();
        assert!(field.read(cx).focus_handle(cx).is_focused(w));
        field
    });
    for marked in ["s", "shui", "shui'd"] {
        win.update(|w, cx| {
            field.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, marked, None, w, cx)
            })
        });
        win.run_until_parked();
        assert_eq!(buffer(&view, win), raw);
    }
    win.update(|w, cx| field.update(cx, |r, cx| r.replace_text_in_range(None, "水电费", w, cx)));
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw.replace("单价", "水电费"));
    win.simulate_keystrokes("enter");
    win.simulate_input("一月");
    let typed = raw.replace("单价", "水电费<br>一月");
    assert_eq!(buffer(&view, win), typed);
    win.simulate_keystrokes("tab");
    click(win, "block-handle");
    click(win, "table-row-after");
    win.run_until_parked();
    win.simulate_input("新行");
    let added = buffer(&view, win);
    assert!(added.contains("<tr><td>新行</td><td></td></tr>"), "{added}");
    click(win, "block-handle");
    click(win, "table-col-after");
    win.run_until_parked();
    win.simulate_input("新列");
    let added = buffer(&view, win);
    assert!(
        added.contains("colspan=\"3\"")
            && added.contains("<tr><td>新行</td><td>新列</td><td></td></tr>"),
        "{added}"
    );
    let last = merged_bounds(win, 6).center();
    win.simulate_click(last, Modifiers::default());
    paste(win, "单价 | A&B\n下一项");
    let final_text = buffer(&view, win);
    assert!(
        final_text.contains("单价 | A&amp;B<br>下一项"),
        "{final_text}"
    );
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), added);
    win.simulate_keystrokes("shift-cmd-z");
    assert_eq!(buffer(&view, win), final_text);
}

#[gpui::test]
fn grid_merged_click_first_line_and_return_to_paragraph(cx: &mut TestAppContext) {
    let raw = "开头\n\n<table><tr><td colspan=\"2\">12345<br>6789</td></tr></table>\n\n尾巴";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let cell = merged_bounds(win, 0);
    win.simulate_click(cell.origin + point(px(3.), px(12.)), Modifiers::default());
    win.run_until_parked();
    win.simulate_input("第一行");
    let expected = raw.replace("12345", "第一行12345");
    assert_eq!(buffer(&view, win), expected);
    let p = win.update(|_, cx| {
        let text = view.read(cx).reader.read(cx);
        let i = expected.find("尾巴").unwrap();
        text.range_rects(i..i + 3)[0].origin
    });
    win.simulate_click(p + point(px(1.), px(7.)), Modifiers::default());
    win.simulate_input("外面");
    assert_eq!(buffer(&view, win), expected.replace("尾巴", "外面尾巴"));
}

fn grid_link(url: &str) -> gpui::Bounds<gpui::Pixels> {
    FRAME.with_borrow(|f| {
        f.grid_links
            .iter()
            .find(|(addr, _)| addr == url)
            .unwrap_or_else(|| panic!("missing {url} in {:?}", f.grid_links))
            .1
    })
}

#[gpui::test]
fn grid_rich_merge_edit_split_save_and_reopen(cx: &mut TestAppContext) {
    let raw = "| 名称 | 资料 |\n| --- | --- |\n| **甲方** [主页](https://example.org) | ![图示][pic] |\n| [说明](#说明) | **乙方** |\n\n## 说明\n\n[pic]: z.png";
    let (view, win, repo) = note(cx, "前言");
    click(win, "close-tab-0");
    std::fs::write(repo.path().join("writing.md"), raw).unwrap();
    image::RgbaImage::from_pixel(160, 90, image::Rgba([0, 128, 0, 255]))
        .save(repo.path().join("z.png"))
        .unwrap();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    click(win, "source-lock");
    focus(win, 1, 0);
    win.simulate_keystrokes("shift-right");
    click_merge(win);
    let merged = buffer(&view, win);
    assert!(
        merged.contains("<a href=\"https://example.org\"")
            && merged.contains("src=\"z.png\"")
            && merged.contains("<strong>乙方</strong>"),
        "{merged}"
    );
    let verify = |win: &mut VisualTestContext| {
        win.run_until_parked();
        poll_until(&view, win, |_| {
            FRAME.with_borrow(|f| !f.grid_images.is_empty())
        });
        let b = merged_bounds(win, 2);
        let link = grid_link("https://example.org");
        assert!(b.contains(&link.center()) && link.size.width < b.size.width / 2.);
        FRAME.with_borrow(|f| {
            assert_eq!(f.grid_images.len(), 1);
            let img = f.grid_images[0];
            assert!(
                b.contains(&img.origin)
                    && b.contains(&img.bottom_right())
                    && img.top() >= link.bottom(),
                "{b:?} {img:?} {link:?}"
            );
            assert!(
                img.size.height > px(25.)
                    && ((img.size.width / img.size.height) - (16. / 9.)).abs() < 0.01
            );
            assert!(
                f.grid_bold.iter().any(|s| s == "甲方") && f.grid_bold.iter().any(|s| s == "乙方"),
                "{:?}",
                f.grid_bold
            );
        });
        link.center()
    };
    let p = verify(win);
    win.simulate_click(p, Modifiers::default());
    assert!(win.opened_url().is_none());
    win.simulate_input("新");
    let edited = buffer(&view, win);
    assert!(
        edited.contains("主新页") || edited.contains("主页新"),
        "{edited}"
    );
    assert!(edited.contains("src=\"z.png\"") && edited.contains("href=\"https://example.org\""));
    let p = verify(win);
    win.simulate_click(
        p,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
    click(win, "block-handle");
    click(win, "table-split");
    win.run_until_parked();
    let split = buffer(&view, win);
    assert!(!split.contains("colspan=\"2\"") && split.contains("<img") && split.contains("<a "));
    verify(win);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), edited);
    verify(win);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    win.simulate_resize(size(px(940.), px(620.)));
    assert_eq!(buffer(&view, win), edited);
    verify(win);
    win.simulate_click(grid_link("#说明").center(), Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor(),
            edited.find("## 说明").unwrap() + 3
        )
    });
}

#[gpui::test]
fn grid_rich_linked_picture_html_only_and_legacy(cx: &mut TestAppContext) {
    let raw = "<table>\n<tr><td colspan=\"2\"><a href=\"#详情\"><img src=\"z.png\" alt=\"照片\" /></a></td></tr>\n</table>\n\n## 详情";
    let (view, win, repo) = note(cx, "空白");
    image::RgbaImage::new(96, 64)
        .save(repo.path().join("z.png"))
        .unwrap();
    click(win, "close-tab-0");
    for text in [
        raw,
        "<table><tr><td colspan=\"2\">[参考][ref]<br>![图][pic]</td></tr></table>\n\n## 详情\n\n[ref]: #详情\n[pic]: z.png",
    ] {
        std::fs::write(repo.path().join("writing.md"), text).unwrap();
        click(win, "file-2");
        poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
        poll_until(&view, win, |_| {
            FRAME.with_borrow(|f| !f.grid_images.is_empty())
        });
        let hit = grid_link("#详情");
        if text == raw {
            assert_eq!(hit, FRAME.with_borrow(|f| f.grid_images[0]));
        }
        win.simulate_click(hit.center(), Modifiers::default());
        win.run_until_parked();
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).cursor(),
                text.find("## 详情").unwrap() + 3
            )
        });
        assert_eq!(buffer(&view, win), text);
        click(win, "close-tab-0");
    }
}

#[gpui::test]
fn grid_rich_composition_and_adjacent_image_delete(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let raw = "<table><tr><td colspan=\"2\"><img src=\"z.png\" alt=\"第一张\"><img src=\"z.png\" alt=\"第二张\"><a href=\"#结尾\">详情</a></td></tr></table>\n\n## 结尾";
    let (view, win, repo) = note(cx, "准备");
    click(win, "close-tab-0");
    image::RgbaImage::new(90, 60)
        .save(repo.path().join("z.png"))
        .unwrap();
    std::fs::write(repo.path().join("writing.md"), raw).unwrap();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    poll_until(&view, win, |_| {
        FRAME.with_borrow(|f| f.grid_images.len() == 2)
    });
    click(win, "source-lock");
    win.run_until_parked();
    let label = grid_link("#结尾").center();
    win.simulate_click(label, Modifiers::default());
    win.run_until_parked();
    let field = win.update(|_, cx| view.read(cx).tools.controls.cell_input().unwrap().clone());
    for marked in ["zh", "zhong'wen"] {
        win.update(|w, cx| {
            field.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, marked, None, w, cx)
            })
        });
        win.run_until_parked();
        assert_eq!(buffer(&view, win), raw);
        FRAME.with_borrow(|f| {
            assert_eq!(f.grid_images.len(), 2);
            assert!(f.grid_images[0].bottom() <= f.grid_images[1].top());
        });
    }
    win.update(|w, cx| field.update(cx, |r, cx| r.replace_text_in_range(None, "中文", w, cx)));
    win.run_until_parked();
    let edited = buffer(&view, win);
    assert!(edited.contains("中文") && edited.contains("href=\"#结尾\""));
    win.simulate_keystrokes("cmd-up right backspace");
    win.run_until_parked();
    let removed = buffer(&view, win);
    assert!(
        !removed.contains("第一张") && removed.contains("第二张"),
        "{removed}"
    );
    assert_eq!(FRAME.with_borrow(|f| f.grid_images.len()), 1);
    win.simulate_click(
        grid_link("#结尾").center(),
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor(),
            removed.find("## 结尾").unwrap() + 3
        )
    });
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    assert!(buffer(&view, win).contains("第一张"));
    assert_eq!(FRAME.with_borrow(|f| f.grid_images.len()), 2);
}

#[gpui::test]
fn grid_rich_cross_file_link_respects_edit_mode_and_scroll(cx: &mut TestAppContext) {
    let raw = format!(
        "<table><tr><td colspan=\"2\">开头 <a href=\"a.go\">源文件</a> 结尾</td></tr></table>\n\n{}",
        "正文\n".repeat(70)
    );
    let (view, win, _repo) = note(cx, &raw);
    let link = grid_link("a.go");
    let cell = merged_bounds(win, 0);
    win.simulate_click(cell.origin + point(px(3.), px(3.)), Modifiers::default());
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw);
    let scroll = |win: &mut VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: link.center(),
            delta: ScrollDelta::Pixels(point(px(0.), dy)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    scroll(win, px(-600.));
    assert!(FRAME.with_borrow(|f| f.grid_links.is_empty()));
    scroll(win, px(900.));
    click(win, "source-lock");
    win.run_until_parked();
    win.simulate_click(
        grid_link("a.go").center(),
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    win.run_until_parked();
    assert!(win.debug_bounds("feedback-toast").is_some());
    assert_eq!(buffer(&view, win), raw);
    click(win, "source-lock");
    win.run_until_parked();
    win.simulate_click(grid_link("a.go").center(), Modifiers::default());
    poll_until(&view, win, |s| {
        !s.busy && s.selected.as_ref().is_some_and(|p| p.ends_with("a.go"))
    });
}

#[gpui::test]
fn grid_rich_only_visible_images_load_once_and_preview(cx: &mut TestAppContext) {
    let (view, win, repo) = note(cx, "准备");
    click(win, "close-tab-0");
    image::RgbaImage::new(320, 180)
        .save(repo.path().join("z.png"))
        .unwrap();
    let raw = format!(
        "<table>\n{}<tr><td colspan=\"2\"><img src=\"offscreen.png\"></td></tr>\n</table>\n\n正文",
        "<tr><td colspan=\"2\"><img src=\"z.png\"></td></tr>\n".repeat(36)
    );
    std::fs::write(repo.path().join("writing.md"), &raw).unwrap();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    poll_until(&view, win, |_| {
        FRAME.with_borrow(|f| f.grid_images.len() > 2)
    });
    for editing in [false, true] {
        if editing {
            click(win, "source-lock");
            win.run_until_parked();
        }
        let position = FRAME.with_borrow(|f| {
            assert_eq!(f.grid_loads, ["z.png"]);
            assert!((2..36).contains(&f.grid_images.len()));
            f.grid_images[1].center()
        });
        win.simulate_click(position, Modifiers::default());
        win.run_until_parked();
        FRAME.with_borrow(|f| {
            assert!(
                f.grid_images.iter().any(|b| b.contains(&position)),
                "{editing} {position:?} {:?}",
                f.grid_images
            )
        });
        win.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            click_count: 2,
            ..Default::default()
        });
        win.simulate_mouse_up(position, gpui::MouseButton::Left, Modifiers::default());
        win.run_until_parked();
        assert!(win.debug_bounds("image-preview-bitmap").is_some());
        win.simulate_keystrokes("escape");
        win.run_until_parked();
        assert_eq!(buffer(&view, win), raw);
    }
}

fn align_cell(win: &mut VisualTestContext, id: &'static str) {
    win.run_until_parked();
    click(win, "block-handle");
    win.run_until_parked();
    let menu = win.debug_bounds("bounded-menu").unwrap();
    assert!(
        menu.contains(&win.debug_bounds(id).expect("cell alignment").center()),
        "{id}"
    );
    click(win, id);
    win.run_until_parked();
}

// Measure the glyphs, not just the underlying alignment attribute.
fn cell_fraction(
    view: &Entity<Workspace>,
    win: &mut VisualTestContext,
    word: &str,
    row: usize,
    col: usize,
) -> f32 {
    win.run_until_parked();
    let rect = win.update(|_, cx| {
        let input = view.read(cx).reader.read(cx);
        let at = input.value().find(word).unwrap();
        input.range_rects(at..at + word.len())[0]
    });
    FRAME.with_borrow(|f| {
        let (area, edges) = &f.tables[row];
        assert!(area.contains(&rect.center()), "{area:?} {rect:?}");
        (rect.center().x - edges[col]) / (edges[col + 1] - edges[col])
    })
}

#[gpui::test]
fn grid_cell_align_independent_edit_undo_and_reopen(cx: &mut TestAppContext) {
    let (view, win, repo) = note(cx, GRID);
    click(win, "source-lock");
    focus(win, 1, 0);
    align_cell(win, "table-cell-right");
    let right = buffer(&view, win);
    assert!(
        right.starts_with("| 产品 | 地区 |\n| :--- | ---: |") && !right.contains("<table"),
        "{right}"
    );
    assert!(cell_fraction(&view, win, "甲", 1, 0) > 0.8);
    assert!(cell_fraction(&view, win, "丙", 2, 0) < 0.2);
    assert!(cell_fraction(&view, win, "产品", 0, 0) < 0.2);
    assert!(FRAME.with_borrow(|f| {
        f.focused_cell
            .unwrap()
            .contains(&f.table_caret.unwrap().center())
    }));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), GRID);
    win.simulate_keystrokes("shift-cmd-z");
    assert_eq!(buffer(&view, win), right);
    focus(win, 1, 0);
    align_cell(win, "table-cell-center");
    assert!((cell_fraction(&view, win, "甲", 1, 0) - 0.5).abs() < 0.02);
    focus(win, 1, 1);
    align_cell(win, "table-cell-left");
    assert!(cell_fraction(&view, win, "乙", 1, 1) < 0.2);
    assert!(cell_fraction(&view, win, "丁", 2, 1) > 0.8);
    win.simulate_keystrokes("shift-tab");
    win.simulate_input("前");
    let saved = buffer(&view, win);
    assert!(saved.contains("前甲"), "{saved}");
    assert!((cell_fraction(&view, win, "前甲", 1, 0) - 0.5).abs() < 0.02);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        saved
    );
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    assert!((cell_fraction(&view, win, "前甲", 1, 0) - 0.5).abs() < 0.02);
    assert!(cell_fraction(&view, win, "乙", 1, 1) < 0.2);
    assert!(cell_fraction(&view, win, "丙", 2, 0) < 0.2);
}

#[gpui::test]
fn grid_cell_align_reverse_range_blank_and_column(cx: &mut TestAppContext) {
    let raw = GRID.replace("甲", "").replace("丙", "丙<br>第二行");
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    focus(win, 2, 0);
    win.simulate_keystrokes("shift-up");
    align_cell(win, "table-cell-center");
    for label in ["丙", "第二行"] {
        assert!((cell_fraction(&view, win, label, 2, 0) - 0.5).abs() < 0.02);
    }
    assert!(cell_fraction(&view, win, "产品", 0, 0) < 0.2);
    focus(win, 1, 0);
    win.simulate_input("填");
    assert!((cell_fraction(&view, win, "填", 1, 0) - 0.5).abs() < 0.02);
    focus(win, 0, 1);
    align_cell(win, "table-cell-left");
    assert!(cell_fraction(&view, win, "地区", 0, 1) < 0.2);
    focus(win, 1, 0);
    align_cell(win, "table-align-right");
    for (word, row) in [("产品", 0), ("填", 1), ("第二行", 2)] {
        assert!(cell_fraction(&view, win, word, row, 0) > 0.8);
    }
    assert!(cell_fraction(&view, win, "地区", 0, 1) < 0.2);
    win.simulate_keystrokes("cmd-z");
    assert!((cell_fraction(&view, win, "填", 1, 0) - 0.5).abs() < 0.02);
}

#[gpui::test]
fn grid_merged_delete_still_requires_confirmation(cx: &mut TestAppContext) {
    let raw = "前文\n\n<table><tr><td colspan=\"2\">水费</td></tr></table>\n\n后文";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let p = merged_bounds(win, 0).center();
    win.simulate_click(p, Modifiers::default());
    for cancel in [true, false] {
        win.run_until_parked();
        click(win, "block-handle");
        click(win, "table-delete");
        win.run_until_parked();
        assert!(win.debug_bounds("table-confirm-delete").is_some());
        assert_eq!(buffer(&view, win), raw);
        if cancel {
            win.simulate_keystrokes("escape");
            assert_eq!(buffer(&view, win), raw);
        } else {
            click(win, "table-confirm-delete");
            assert!(!buffer(&view, win).contains("<table>"));
            win.simulate_keystrokes("cmd-z");
            assert_eq!(buffer(&view, win), raw);
        }
    }
}

#[gpui::test]
fn grid_cell_align_keyboard_skips_metadata_and_edits_content(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let raw = GRID.replace('乙', "<!--alula:align=center-->乙");
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    focus(win, 1, 0);
    let reader = win.update(|_, cx| view.read(cx).reader.clone());
    let cursor = |win: &mut VisualTestContext| win.update(|_, cx| reader.read(cx).cursor());
    win.simulate_keystrokes("tab backspace");
    assert_eq!(cursor(win), raw.find('乙').unwrap());
    win.simulate_keystrokes("left");
    assert_eq!(cursor(win), raw.find("甲 |").unwrap() + "甲".len());
    win.simulate_keystrokes("delete right");
    assert_eq!(cursor(win), raw.find('乙').unwrap());
    win.simulate_keystrokes("right");
    assert_eq!(cursor(win), raw.find('乙').unwrap() + "乙".len());
    win.simulate_keystrokes("left");
    assert_eq!(buffer(&view, win), raw);
    win.simulate_keystrokes("delete");
    assert_eq!(buffer(&view, win), raw.replace('乙', ""));
    win.update(|w, cx| {
        reader.update(cx, |r, cx| {
            r.replace_and_mark_text_in_range(None, "shui", None, w, cx)
        })
    });
    assert!((cell_fraction(&view, win, "shui", 1, 1) - 0.5).abs() < 0.02);
    win.update(|w, cx| reader.update(cx, |r, cx| r.replace_text_in_range(None, "水", w, cx)));
    assert_eq!(buffer(&view, win), raw.replace('乙', "水"));
    assert!((cell_fraction(&view, win, "水", 1, 1) - 0.5).abs() < 0.02);
    win.simulate_keystrokes("shift-left cmd-c");
    win.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "甲\t水"));
}

#[gpui::test]
fn grid_cell_align_images_keep_column_width_and_merge(cx: &mut TestAppContext) {
    let raw = GRID
        .replace("甲", "![图](sample.png)")
        .replace("丙", "![图](sample.png)");
    let (view, win, repo) = note(cx, "前言");
    click(win, "close-tab-0");
    std::fs::write(repo.path().join("writing.md"), raw).unwrap();
    image::RgbaImage::from_pixel(60, 30, image::Rgba([24, 63, 124, 255]))
        .save(repo.path().join("sample.png"))
        .unwrap();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    click(win, "source-lock");
    win.run_until_parked();
    let edges = FRAME.with_borrow(|f| f.tables[1].1.clone());
    focus(win, 1, 1);
    win.simulate_keystrokes("shift-tab");
    align_cell(win, "table-cell-right");
    FRAME.with_borrow(|f| {
        assert_eq!(f.tables[1].1, edges);
        assert_eq!(f.images.len(), 2);
        assert!(
            (f.images[0].right() - edges[1]).abs() < px(14.),
            "{:?} {edges:?}",
            f.images
        );
        assert!((f.images[1].left() - edges[0]).abs() < px(14.));
    });
    win.simulate_keystrokes("shift-right");
    click_merge(win);
    let html = buffer(&view, win);
    assert!(
        html.contains("colspan=\"2\"")
            && html.contains("align=\"right\"")
            && !html.contains("alula:align="),
        "{html}"
    );
    poll_until(&view, win, |_| {
        FRAME.with_borrow(|f| f.grid_images.len() == 2)
    });
    FRAME.with_borrow(|f| {
        assert_eq!(f.grid_images.len(), 2);
        let [merged, other] = [2, 3].map(|i| {
            f.grid_images
                .iter()
                .find(|image| f.merged_cells[i].contains(&image.center()))
                .unwrap()
        });
        assert!((merged.right() - f.merged_cells[2].right()).abs() < px(14.));
        assert!((other.left() - f.merged_cells[3].left()).abs() < px(14.));
    });
    win.simulate_keystrokes("cmd-z");
    assert!(!buffer(&view, win).contains("<table"));
}

// Sample a whole virtual window in a separate process. Each operation
// includes the menu, the document update, text layout and a fresh paint.
#[cfg(target_os = "macos")]
#[gpui::test]
fn grid_cell_alignment_memory_sample(cx: &mut TestAppContext) {
    if std::env::var_os("ALULA_MARKDOWN_BENCH").is_none() {
        return;
    }
    let raw = format!(
        "| 甲 | 乙 | 丙 | 丁 |\n| --- | --- | --- | --- |\n{}\n末尾",
        "| 费用 | 2026 | 水费 | 45 |\n".repeat(300)
    );
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    let sample = |stage| memory_sample(stage, std::process::id());
    sample("open");
    for cycle in 0..5 {
        let timer = std::time::Instant::now();
        for id in ["table-cell-right", "table-cell-center", "table-cell-left"] {
            focus(win, 1, 0);
            align_cell(win, id);
            poll_until(&view, win, |s| {
                s.tools.live_task.is_none() && s.tools.live.is_some()
            });
        }
        assert_eq!(buffer(&view, win), raw);
        eprintln!("cycle={cycle} elapsed={:?}", timer.elapsed());
        sample("cycle");
    }
    click(win, "close-tab-0");
    win.run_until_parked();
    sample("closed");
}
