use super::*;
use gpui::{MouseButton::Left, VisualTestContext};

const TABLE: &str = "| 姓名 | 数量 | 备注 |\n| --- | :---: | ---: |\n| 甲 | 2 | A\\|B |\n| 乙 | 3 | **好** |\n\n尾段";

fn text(view: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
}

fn cell(cx: &mut VisualTestContext, col: usize, row: usize) -> gpui::Point<gpui::Pixels> {
    let rect = cx.debug_bounds("markdown-live").unwrap();
    let y = (row as f32 + 0.5) * 25.;
    point(
        rect.left() + rect.size.width * ((col as f32 + 0.5) / 3.),
        rect.top() + px(y),
    )
}

#[gpui::test]
fn alula_table_focus_tracks_caret_and_menu(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = TABLE.replace('甲', "计费服务");
    cx.simulate_input(&raw);
    cx.run_until_parked();
    let (row, edges) = FRAME.with_borrow(|f| f.tables[1].clone());
    let p = point(edges[1] - px(15.), row.center().y);
    cx.simulate_click(p, Modifiers::default());
    cx.run_until_parked();
    let caret = cx.update(|w, cx| {
        let input = view.read(cx).reader.read(cx);
        assert!(input.focus_handle(cx).is_focused(w));
        assert_eq!(
            input.cursor(),
            raw.find("计费服务").unwrap() + "计费服务".len()
        );
        input.caret_bounds().unwrap()
    });
    let outline = FRAME
        .with_borrow(|f| f.focused_cell)
        .expect("clicked cell has a focus ring");
    assert_eq!(FRAME.with_borrow(|f| f.table_caret), Some(caret));
    assert!(outline.contains(&p) && outline.contains(&caret.center()));
    assert_eq!((outline.left(), outline.right()), (edges[0], edges[1]));
    assert_eq!(outline.size.height, row.size.height);
    assert!(cx.debug_bounds("block-handle").unwrap().size.width >= px(24.));
    action(cx, "table-align-center");
    assert_eq!(text(&view, cx), raw.replace("| --- |", "| :---: |"));
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    let blank = cx.debug_bounds("markdown-live").unwrap().center();
    cx.simulate_click(blank, Modifiers::default());
    cx.run_until_parked();
    assert!(FRAME.with_borrow(|f| f.focused_cell.is_none()));
    assert_eq!(text(&view, cx), raw);
    cx.simulate_click(p, Modifiers::default());
    cx.simulate_keystrokes("shift-right");
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-selection-1x2").is_some());
    assert!(FRAME.with_borrow(|f| f.focused_cell.is_none() && f.table_caret.is_none()));
    cx.simulate_keystrokes("escape cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    click(cx, "source-lock");
    assert!(FRAME.with_borrow(|f| f.focused_cell.is_none() && f.table_caret.is_none()));
    click(cx, "close-tab-0");
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content_loaded && s.rendered.is_some());
    click(cx, "source-lock");
    cx.simulate_click(p, Modifiers::default());
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert_eq!(
        FRAME.with_borrow(|f| f.focused_cell.unwrap().left()),
        edges[1]
    );
    click(cx, "block-handle");
    assert_menu_fits(cx, "bounded-menu", "block-new");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_table_tab_traverses_cells_without_rewriting_source(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = TABLE.replace('2', "").replace('甲', "甲<br>乙");
    cx.simulate_input(&raw);
    cx.run_until_parked();
    let p = cell(cx, 2, 0);
    cx.simulate_click(p, Modifiers::default());
    for (key, row, col) in [
        ("tab", 1, 0),
        ("tab", 1, 1),
        ("tab", 1, 2),
        ("shift-tab", 1, 1),
        ("shift-tab", 1, 0),
        ("shift-tab", 0, 2),
    ] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(text(&view, cx), raw);
        let caret = cx.update(|_, cx| view.read(cx).reader.read(cx).caret_bounds().unwrap());
        FRAME.with_borrow(|f| {
            let (rect, edges) = &f.tables[row];
            assert!(rect.contains(&caret.center()), "{rect:?} {caret:?}");
            assert!(edges[col] < caret.left() && caret.right() < edges[col + 1]);
            assert!(f.focused_cell.unwrap().contains(&caret.center()));
        });
    }
    cx.simulate_keystrokes("tab tab");
    cx.simulate_input("45");
    assert_eq!(text(&view, cx), raw.replace("乙 |  |", "乙 | 45 |"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_table_tab_edges_and_wide_columns(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = format!("|{}\n|{}\n\n结束", " 表头 |".repeat(16), "---|".repeat(16));
    cx.simulate_input(&raw);
    cx.run_until_parked();
    let first = FRAME.with_borrow(|f| f.tables[0].0);
    let p = point(first.left() + px(25.), first.center().y);
    cx.simulate_click(p, Modifiers::default());
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(text(&view, cx), raw);
    for _ in 1..16 {
        cx.simulate_keystrokes("tab");
    }
    cx.run_until_parked();
    assert_eq!(text(&view, cx), raw);
    FRAME.with_borrow(|f| {
        assert!(f.overflow[0].0 && !f.overflow[0].1);
        assert!(first.contains(&f.table_caret.unwrap().center()));
    });
    cx.simulate_event(ScrollWheelEvent {
        position: first.center(),
        delta: ScrollDelta::Pixels(point(px(150.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(FRAME.with_borrow(|f| f.overflow[0].0 && f.overflow[0].1));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let extra = format!("\n|{}\n\n", "  |".repeat(16));
    assert_eq!(text(&view, cx), raw.replace("\n\n", &extra));
    FRAME.with_borrow(|f| {
        assert!(!f.overflow[0].0 && f.overflow[0].1);
        assert!(f.tables[1].0.contains(&f.table_caret.unwrap().center()));
    });
    cx.simulate_keystrokes("shift-tab");
    cx.run_until_parked();
    assert!(FRAME.with_borrow(|f| f.overflow[0].0 && !f.overflow[0].1));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_table_tab_preserves_short_rows_and_source_entry(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = "| 标题 | 内容 |\n|---|---|\n| 短行 |\n| 下行 | 末格 |";
    cx.simulate_input(raw);
    cx.run_until_parked();
    // The closing pipe is outside the last cell, so Tab here is plain input.
    assert!(FRAME.with_borrow(|f| f.focused_cell.is_none()));
    let p = FRAME.with_borrow(|f| f.tables[1].0);
    cx.simulate_click(
        point(p.left() + px(25.), p.center().y),
        Modifiers::default(),
    );
    cx.simulate_keystrokes("tab");
    let cursor =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).reader.read(cx).cursor());
    assert_eq!(cursor(cx), raw.find("下行").unwrap());
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(cursor(cx), raw.find("短行").unwrap());
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_table_actions_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(TABLE);
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-row-after").is_none());
    let p = cell(cx, 1, 1);
    cx.simulate_click(p, Modifiers::default());
    action(cx, "table-row-after");
    let added = TABLE.replace("| 乙", "|  |  |  |\n| 乙");
    assert_eq!(text(&view, cx), added);
    cx.simulate_input("四");
    assert!(text(&view, cx).contains("|  | 四 |  |"));
    action(cx, "table-col-before");
    let expanded = text(&view, cx);
    assert!(
        expanded.starts_with("| 姓名 |  | 数量 | 备注 |\n| --- | --- | :---: | ---: |"),
        "{expanded}"
    );
    assert!(expanded.contains("| 甲 |  | 2 | A\\|B |"));
    action(cx, "table-col-delete");
    action(cx, "table-row-delete");
    assert_eq!(text(&view, cx), TABLE);
    cx.simulate_keystrokes("cmd-z");
    assert!(text(&view, cx).contains("|  | 四 |  |"));
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(text(&view, cx), TABLE);
    cx.simulate_click(p, Modifiers::default());
    action(cx, "table-align-right");
    let aligned = TABLE.replace(":---:", "---:");
    assert_eq!(text(&view, cx), aligned);
    action(cx, "table-delete");
    assert_eq!(text(&view, cx), aligned);
    click(cx, "table-cancel");
    assert_eq!(text(&view, cx), aligned);
    action(cx, "table-delete");
    click(cx, "table-confirm-delete");
    assert_eq!(text(&view, cx), "\n\n尾段");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), aligned);
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        aligned
    );
    click(cx, "close-tab-0");
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content_loaded && s.rendered.is_some());
    click(cx, "source-lock");
    assert_eq!(text(&view, cx), aligned);
}

#[gpui::test]
fn alula_table_drag_and_keyboard_selection(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(TABLE);
    cx.run_until_parked();
    let anchor = cell(cx, 2, 2);
    let end = cell(cx, 1, 1);
    crate::ui::live_markdown::BLOCKS.take();
    cx.simulate_mouse_down(anchor, Left, Modifiers::default());
    cx.simulate_mouse_move(end, Left, Modifiers::default());
    cx.simulate_mouse_up(end, Left, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-selection-2x2").is_some());
    assert!(crate::ui::live_markdown::BLOCKS.take().selected_cells >= 4);
    cx.simulate_keystrokes("cmd-c");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "2\tA\\|B\n3\t**好**"
        )
    });
    cx.simulate_keystrokes("backspace");
    assert_eq!(
        text(&view, cx),
        TABLE
            .replace("2 | A\\|B", " | ")
            .replace("3 | **好**", " | ")
    );
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), TABLE);
    let header = cell(cx, 1, 0);
    cx.simulate_click(header, Modifiers::default());
    cx.simulate_keystrokes("shift-down shift-down");
    assert!(cx.debug_bounds("table-selection-3x1").is_some());
    cx.simulate_keystrokes("shift-up");
    assert!(cx.debug_bounds("table-selection-2x1").is_some());
    cx.simulate_keystrokes("escape");
    cx.simulate_click(end, Modifiers::default());
    action(cx, "table-select-col");
    action(cx, "table-col-delete");
    assert_eq!(
        text(&view, cx),
        "| 姓名 | 备注 |\n| --- | ---: |\n| 甲 | A\\|B |\n| 乙 | **好** |\n\n尾段"
    );
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_click(end, Modifiers::default());
    action(cx, "table-select-row");
    cx.simulate_keystrokes("shift-down");
    action(cx, "table-row-delete");
    assert_eq!(
        text(&view, cx),
        "| 姓名 | 数量 | 备注 |\n| --- | :---: | ---: |\n\n尾段"
    );
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), TABLE);
    cx.simulate_click(end, Modifiers::default());
    cx.simulate_keystrokes("shift-down");
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    cx.simulate_click(end, Modifiers::default());
    cx.simulate_input("5");
    assert_eq!(text(&view, cx), TABLE.replace("2 |", "25 |"));
}

fn action(cx: &mut VisualTestContext, id: &'static str) {
    click(cx, "block-handle");
    cx.run_until_parked();
    click(cx, id);
    cx.run_until_parked();
}

fn assert_menu_fits(cx: &mut VisualTestContext, menu: &'static str, item: &'static str) {
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-editor").unwrap();
    let card = cx.debug_bounds(menu).unwrap();
    let last = cx.debug_bounds(item).unwrap();
    assert!(
        card.top() >= area.top() + px(8.) && card.bottom() <= area.bottom() - px(8.),
        "{menu} {card:?} outside {area:?}"
    );
    assert!(
        last.bottom() <= card.bottom() && last.top() >= card.top(),
        "{item} {last:?} outside {card:?}"
    );
}

#[gpui::test]
fn alula_table_menu_stays_above_the_status_bar(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = format!(
        "{}\n{}",
        "前文\n".repeat(40),
        TABLE.trim_end_matches("\n\n尾段")
    );
    cx.simulate_input(&raw);
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let p = point(area.left() + px(110.), area.bottom() - px(12.));
    cx.simulate_click(p, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("block-handle").unwrap().center().y > area.bottom() - px(30.));
    click(cx, "block-handle");
    assert_menu_fits(cx, "bounded-menu", "block-new");
    assert!(cx.debug_bounds("table-select-row").unwrap().top() >= area.top());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    action(cx, "table-delete");
    assert_menu_fits(cx, "table-confirm-card", "table-cancel");
    click(cx, "table-cancel");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), raw);
    cx.simulate_resize(size(px(980.), px(470.)));
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.left() + px(110.), area.bottom() - px(12.)),
        Modifiers::default(),
    );
    cx.run_until_parked();
    click(cx, "block-handle");
    assert_menu_fits(cx, "bounded-menu", "table-select-row");
    cx.simulate_keystrokes("up");
    assert_menu_fits(cx, "bounded-menu", "block-new");
    click(cx, "block-new");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), format!("{raw}\n\n"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_table_menu_reflows_while_open(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(TABLE);
    cx.simulate_keystrokes("cmd-up");
    cx.run_until_parked();
    let first = cell(cx, 0, 0);
    cx.simulate_click(first, Modifiers::default());
    cx.run_until_parked();
    click(cx, "block-handle");
    assert_menu_fits(cx, "bounded-menu", "block-new");
    cx.simulate_resize(size(px(980.), px(470.)));
    assert_menu_fits(cx, "bounded-menu", "table-select-row");
    let menu = cx.debug_bounds("bounded-menu").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: menu.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -menu.size.height)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    assert_menu_fits(cx, "bounded-menu", "block-new");
    cx.simulate_resize(size(px(1400.), px(900.)));
    assert_menu_fits(cx, "bounded-menu", "table-select-row");
    assert_menu_fits(cx, "bounded-menu", "block-new");
    cx.simulate_keystrokes("escape");
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    cx.run_until_parked();
    cx.simulate_click(first, Modifiers::default());
    cx.run_until_parked();
    click(cx, "block-handle");
    assert_menu_fits(cx, "bounded-menu", "block-new");
    click(cx, "table-row-after");
    cx.run_until_parked();
    assert_eq!(text(&view, cx).lines().count(), TABLE.lines().count() + 1);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), TABLE);
}

#[gpui::test]
fn alula_block_menu_and_conversion_fit_the_editor(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = format!("{}\n段落", "前文\n".repeat(40));
    cx.simulate_input(&raw);
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    click(cx, "block-handle");
    assert_menu_fits(cx, "bounded-menu", "block-delete");
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(area.center(), Modifiers::default());
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    click(cx, "block-handle");
    cx.simulate_keystrokes("down down right");
    assert_menu_fits(cx, "bounded-submenu", "Mermaid 图表");
    click(cx, "Mermaid 图表");
    cx.run_until_parked();
    assert!(text(&view, cx).ends_with("```mermaid\n段落\n```"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_block_handle_converts_and_duplicates(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.run_until_parked();
    assert!(cx.debug_bounds("block-handle").is_some(), "empty paragraph");
    cx.simulate_input("第一段\n\n草稿");
    cx.run_until_parked();
    let handle = cx.debug_bounds("block-handle").unwrap();
    let area = cx.debug_bounds("markdown-live").unwrap();
    assert!(handle.right() <= area.left());
    action(cx, "block-copy");
    assert_eq!(text(&view, cx), "第一段\n\n草稿\n\n草稿");
    click(cx, "block-handle");
    cx.simulate_keystrokes("down down right enter");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "第一段\n\n草稿\n\n```\n草稿\n```");
    action(cx, "block-new");
    cx.simulate_input("尾段");
    assert!(text(&view, cx).ends_with("```\n\n尾段"));
    action(cx, "block-delete");
    assert!(text(&view, cx).ends_with("```\n\n"));
    cx.simulate_keystrokes("cmd-z");
    assert!(text(&view, cx).ends_with("尾段"));
}

#[gpui::test]
fn alula_table_selection_after_scroll_and_cancel(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = format!(
        "{}{}\n\n{}{}",
        "前文\n".repeat(14),
        TABLE,
        TABLE,
        "\n后文".repeat(50)
    );
    cx.simulate_input(&raw);
    cx.simulate_keystrokes("cmd-up");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let line = cx.update(|_, cx| {
        let p = &view.read(cx).settings;
        px(p.markdown_size as f32 * p.markdown_leading as f32 / 100.).round()
    });
    // One block boundary between the 14-line paragraph and the table.
    let gap = cx.update(|_, cx| px(view.read(cx).settings.markdown_size as f32 * 0.5).round());
    let target = point(area.left() + px(40.), area.top() + line * 15.5 + gap);
    cx.simulate_click(target, Modifiers::default());
    cx.run_until_parked();
    let marker = cx.debug_bounds("block-handle").unwrap();
    let position = cx.update(|_, cx| view.read(cx).reader.read(cx).cursor_position());
    assert_eq!(position.line, 16);
    assert!((marker.center().y - target.y).abs() < px(1.));
    cx.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -line * 6.)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    let moved = cx.debug_bounds("block-handle").unwrap();
    assert!(moved.center().y < marker.center().y - line * 4.);
    action(cx, "table-delete");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), raw);
    let from = point(area.left() + px(40.), moved.center().y + line);
    let to = point(area.center().x, moved.center().y);
    cx.simulate_click(from, Modifiers::default());
    cx.simulate_click(
        to,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    cx.simulate_keystrokes("cmd-c");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "甲\t2\n乙\t3"
        )
    });
    action(cx, "table-align-left");
    assert_eq!(
        text(&view, cx),
        raw.replacen("--- | :---:", ":--- | :---", 1)
    );
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_block_menu_empty_line_diagram_and_dismiss(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("标题\n\n");
    cx.run_until_parked();
    click(cx, "block-handle");
    cx.simulate_keystrokes("escape");
    cx.simulate_input("保留");
    assert_eq!(text(&view, cx), "标题\n\n保留");
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_keystrokes("cmd-down");
    let before = text(&view, cx);
    click(cx, "block-handle");
    cx.simulate_keystrokes("down down right");
    cx.run_until_parked();
    click(cx, "Mermaid 图表");
    cx.run_until_parked();
    assert!(text(&view, cx).ends_with("```mermaid\ngraph LR\nA --> B\n```"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), before);
}

fn convert_to_table(cx: &mut VisualTestContext) {
    click(cx, "block-handle");
    cx.simulate_keystrokes("down down right");
    cx.run_until_parked();
    click(cx, "表格");
    cx.run_until_parked();
}

#[gpui::test]
fn alula_convert_to_table_from_empty_paragraph(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("前段\n\n后段");
    cx.simulate_keystrokes("cmd-up down");
    cx.run_until_parked();
    convert_to_table(cx);
    let expected = "前段\n\n|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |\n\n后段";
    assert_eq!(text(&view, cx), expected);
    assert!(cx.debug_bounds("markdown-table-insert").is_none());
    cx.simulate_input("负责人");
    cx.simulate_keystrokes("down");
    cx.simulate_input("小林");
    let saved = expected
        .replacen("|  |", "| 负责人 |", 1)
        .replacen("\n|  |", "\n| 小林 |", 1);
    assert_eq!(text(&view, cx), saved);
    action(cx, "table-col-after");
    assert!(text(&view, cx).contains("| --- | --- | --- | --- |"));
    cx.simulate_keystrokes("cmd-z cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        saved
    );
    click(cx, "close-tab-0");
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content_loaded && s.rendered.is_some());
    assert!(crate::ui::live_markdown::FRAME.with_borrow(|f| !f.tables.is_empty()));
}

#[gpui::test]
fn alula_convert_to_table_keeps_text_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = "标题\n\n姓名\t分工\t备注\n小林\t校对\tA|B\n\n结尾";
    cx.simulate_input(raw);
    cx.simulate_keystrokes("cmd-up down down");
    cx.run_until_parked();
    convert_to_table(cx);
    let result = text(&view, cx);
    assert!(
        result.contains("| 姓名 | 分工 | 备注 |\n| --- | --- | --- |\n| 小林 | 校对 | A\\|B |"),
        "{result}"
    );
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(text(&view, cx), result);
    click(cx, "markdown-toggle");
    assert_eq!(text(&view, cx), result);
}

#[gpui::test]
fn alula_block_spacing_tracks_caret_and_code(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::{CARET_ROWS, CODE_PANEL};
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = "地方\n## 第三方\n```java\npublic\n```\n> 备注\n\n```sql\nSELECT 1;\n```";
    CODE_PANEL.take();
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.to_owned())));
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(text(&view, cx), raw);
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let panels = CODE_PANEL.take();
    let rows = &panels[panels.len() - 6..];
    let height = rows[0].bounds.size.height;
    assert!((rows[0].bounds.top() - area.top() - height * 2.) >= px(12.));
    assert_eq!(rows[0].bounds.bottom(), rows[1].bounds.top());
    assert_eq!(rows[1].bounds.bottom(), rows[2].bounds.top());
    let gap = rows[3].bounds.top() - rows[2].bounds.top() - height * 3.;
    assert!(
        (px(6.)..=px(12.)).contains(&gap),
        "only the quote should get an extra gap: {gap:?}"
    );
    CARET_ROWS.take();
    cx.simulate_click(
        point(area.left() + px(18.), rows[1].bounds.center().y),
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(CARET_ROWS.take().last(), Some(&rows[1].bounds.top()));
    cx.simulate_input("X");
    assert_eq!(text(&view, cx), raw.replace("public", "Xpublic"));
    cx.simulate_keystrokes("cmd-z");
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    assert_eq!(text(&view, cx), raw);
}

#[gpui::test]
fn alula_code_copy_targets_only_the_visible_body(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let body = "  public void run() {\n\n    输出(42);  \n  }";
    let raw = format!("## 第三方\n```java\n{body}\n```\n\n~~~\n  第二段\n~~~\n\n结尾");
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.clone())));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let first = cx.debug_bounds("live-code-copy-0").unwrap();
    let panels = crate::ui::live_markdown::CODE_PANEL.take();
    let header = panels
        .iter()
        .find(|row| row.bounds.contains(&first.center()))
        .unwrap()
        .bounds;
    let inset = header.right() - first.center().x;
    assert!(
        (px(19.)..=px(23.)).contains(&inset),
        "copy center inset {inset:?}, {first:?}, {header:?}"
    );
    assert!((header.center().y - first.center().y).abs() <= px(1.));
    assert!(first.top() > area.top() + px(25.) && first.top() < area.top() + px(45.));
    click(cx, "live-code-copy-0");
    cx.update(|_, cx| {
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), body);
        assert_eq!(view.read(cx).reader.read(cx).cursor(), raw.len());
    });
    cx.simulate_input("续");
    assert_eq!(text(&view, cx), format!("{raw}续"));
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), raw);
    click(cx, "live-code-copy-1");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "  第二段"
        )
    });
    assert_eq!(text(&view, cx), raw);
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(text(&view, cx), format!("{raw}续"));
    cx.simulate_keystrokes("cmd-z cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    click(cx, "source-lock");
    cx.run_until_parked();
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("preview".into())));
    let copy = cx.debug_bounds("preview-code-copy-11").unwrap();
    cx.simulate_click(copy.center(), Modifiers::default());
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "  第二段"
        );
        assert!(!view.read(cx).tools.modified);
    });
}

#[gpui::test]
fn alula_code_copy_after_scrolling_and_editing(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = "## 开始\n```js\nlet n = 1\n```\n".repeat(15) + "### 最后\n```sql\nSELECT 42\n```";
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.clone())));
    cx.simulate_keystrokes("cmd-v cmd-down up cmd-right");
    cx.run_until_parked();
    cx.simulate_input(";");
    cx.run_until_parked();
    let panels = crate::ui::live_markdown::CODE_PANEL.take();
    let header = panels[panels.len() - 3].bounds;
    let area = cx.debug_bounds("markdown-live").unwrap();
    assert!(header.top() > area.center().y && header.bottom() < area.bottom());
    cx.simulate_click(
        point(header.right() - px(22.), header.center().y),
        Modifiers::default(),
    );
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "SELECT 42;"
        )
    });
    assert_eq!(text(&view, cx), raw.replace("SELECT 42", "SELECT 42;"));
    cx.simulate_keystrokes("cmd-up");
    cx.run_until_parked();
    click(cx, "live-code-copy-0");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "let n = 1"
        )
    });
}

const FEES: &str =
    "| 地方 | 项目 | 备注 |\n| --- | --- | --- |\n| 地方 |  |  |\n| 是否水电费 |  |  |\n\n正文";

#[gpui::test]
fn alula_table_multiline_enter_keeps_grid(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(FEES);
    cx.simulate_keystrokes("cmd-up right right down down right right");
    cx.simulate_keystrokes("enter");
    let extended = FEES.replace("\n\n正文", "\n|  |  |  |\n\n正文");
    assert_eq!(text(&view, cx), extended);
    cx.simulate_input("新行");
    assert_eq!(
        text(&view, cx),
        extended.replace("|  |  |  |", "| 新行 |  |  |")
    );
    cx.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(text(&view, cx), FEES);
    cx.simulate_keystrokes("cmd-up enter");
    assert_eq!(text(&view, cx), FEES);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 2));
}

#[gpui::test]
fn alula_table_multiline_geometry(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(FEES);
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let h = cx.update(|_, cx| {
        let p = &view.read(cx).settings;
        px(p.markdown_size as f32 * p.markdown_leading as f32 / 100.).round()
    });
    for (row, source) in [(0, 0), (1, 2), (2, 3), (0, 0)] {
        let at = point(area.left() + px(55.), area.top() + h * (row as f32 + 0.5));
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, source));
        assert!((cx.debug_bounds("block-handle").unwrap().center().y - at.y).abs() < px(1.));
    }
    assert_eq!(text(&view, cx), FEES);
}

#[gpui::test]
fn alula_table_multiline_edit_and_reopen(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(FEES);
    cx.simulate_keystrokes("cmd-up right right down down right right");
    let cursor =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).reader.read(cx).cursor());
    let at = FEES.find("水电费").unwrap();
    assert_eq!(cursor(cx), at);
    cx.simulate_keystrokes("shift-enter");
    let split = FEES.replace("是否水", "是否<br>水");
    assert_eq!(text(&view, cx), split);
    assert_eq!(cursor(cx), at + 4);
    cx.simulate_keystrokes("left");
    assert_eq!(cursor(cx), at);
    cx.simulate_keystrokes("right backspace");
    assert_eq!(text(&view, cx), FEES);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), split);
    cx.simulate_keystrokes("cmd-up right right down down");
    cx.run_until_parked();
    let top = cx.debug_bounds("block-handle").unwrap().center().y;
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let bottom = cx.debug_bounds("block-handle").unwrap().center().y;
    assert!(bottom - top >= px(24.));
    assert_eq!(cursor(cx), at + 4);
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(point(area.left() + px(110.), bottom), Modifiers::default());
    cx.simulate_input("？");
    let saved = split.replace("水电费", "水电费？");
    assert_eq!(text(&view, cx), saved);
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        saved
    );
    click(cx, "close-tab-0");
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content_loaded && s.rendered.is_some());
    let (first, second) =
        crate::ui::live_markdown::FRAME.with_borrow(|f| (f.tables[1].0, f.tables[2].0));
    assert!(
        second.size.height > first.size.height + px(15.),
        "{first:?}, {second:?}"
    );
    click(cx, "source-lock");
    assert_eq!(text(&view, cx), saved);
    click(cx, "markdown-toggle");
    assert_eq!(text(&view, cx), saved);
}

#[gpui::test]
fn alula_table_multiline_header_paste_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input(FEES);
    cx.run_until_parked();
    let header = cell(cx, 1, 0);
    cx.simulate_click(header, Modifiers::default());
    cx.simulate_keystrokes("shift-enter shift-enter");
    cx.simulate_input("设备");
    let edited = FEES.replace("项目", "项目<br><br>设备");
    assert_eq!(text(&view, cx), edited);
    cx.simulate_keystrokes("up delete");
    assert_eq!(text(&view, cx), edited.replace("<br><br>", "<br>"));
    cx.simulate_keystrokes("cmd-z enter");
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("甲\r\n乙|丙\n丁".into()))
    });
    cx.simulate_keystrokes("cmd-v");
    let pasted = edited.replace("| 地方 |  |", "| 地方 | 甲<br>乙\\|丙<br>丁 |");
    assert_eq!(text(&view, cx), pasted);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), edited);
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(text(&view, cx), pasted);
    action(cx, "table-col-after");
    assert!(text(&view, cx).contains("甲<br>乙\\|丙<br>丁"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), pasted);
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.left() + px(100.), header.y + px(150.)),
        Modifiers::default(),
    );
    cx.simulate_input("？");
    assert_eq!(text(&view, cx), pasted.replace("水电费", "水电费？"));
}

#[gpui::test]
fn alula_table_multiline_scroll_and_exit(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = format!(
        "{}{}",
        "前段\n".repeat(70),
        FEES.trim_end_matches("\n\n正文")
    );
    cx.simulate_input(&raw);
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let at = point(area.left() + px(165.), area.bottom() - px(12.));
    cx.simulate_click(at, Modifiers::default());
    for value in ["一", "二", "三"] {
        cx.simulate_keystrokes("shift-enter");
        cx.simulate_input(value);
        cx.run_until_parked();
        let y = cx.debug_bounds("block-handle").unwrap().center().y;
        assert!((y - at.y).abs() < px(2.), "{at:?} {y:?}");
    }
    let edited = raw.replace("水电费", "水电费<br>一<br>二<br>三");
    assert_eq!(text(&view, cx), edited);
    cx.simulate_keystrokes("up up");
    cx.simulate_input("改");
    assert_eq!(text(&view, cx), edited.replace("<br>一", "<br>一改"));
    cx.simulate_keystrokes("cmd-z cmd-down enter");
    assert_eq!(text(&view, cx), format!("{edited}\n"));
    cx.simulate_keystrokes("enter");
    cx.simulate_input("后文");
    assert_eq!(text(&view, cx), format!("{edited}\n\n后文"));
}

#[gpui::test]
fn alula_smart_list_from_menu(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("第一项");
    click(cx, "block-handle");
    cx.simulate_keystrokes("down down right");
    cx.run_until_parked();
    click(cx, "无序列表");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "- 第一项");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&view, cx), "- 第一项\n- ");
    cx.simulate_input("第二项");
    cx.simulate_keystrokes("enter tab");
    assert_eq!(text(&view, cx), "- 第一项\n- 第二项\n  - ");
    cx.simulate_input("子项");
    cx.simulate_keystrokes("enter enter");
    assert_eq!(text(&view, cx), "- 第一项\n- 第二项\n  - 子项\n- ");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&view, cx), "- 第一项\n- 第二项\n  - 子项\n");
    cx.simulate_keystrokes("cmd-z");
    assert!(text(&view, cx).ends_with("\n- "));
    cx.simulate_keystrokes("backspace");
    assert!(text(&view, cx).ends_with("子项\n"));
    cx.simulate_input("> 9) [X] 已完成");
    cx.simulate_keystrokes("enter");
    assert!(text(&view, cx).ends_with("\n> 10) [ ] "));
    cx.simulate_keystrokes("enter enter");
    assert!(text(&view, cx).ends_with("已完成\n"));
}

#[gpui::test]
fn alula_smart_split_and_literal(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("* 甲乙");
    cx.simulate_keystrokes("left enter");
    assert_eq!(text(&view, cx), "* 甲\n* 乙");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), "* 甲乙");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("\n\n```md");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("- 示例");
    cx.simulate_keystrokes("enter");
    assert!(text(&view, cx).ends_with("- 示例\n\n```"));
}

#[gpui::test]
fn alula_smart_inline_and_indent(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("中文");
    cx.simulate_keystrokes("cmd-a cmd-b");
    assert_eq!(text(&view, cx), "**中文**");
    cx.simulate_keystrokes("cmd-i");
    assert_eq!(text(&view, cx), "***中文***");
    cx.simulate_keystrokes("cmd-i cmd-b cmd-i");
    assert_eq!(text(&view, cx), "*中文*");
    cx.simulate_keystrokes("cmd-i cmd-down shift-cmd-x");
    cx.simulate_input("完成");
    assert_eq!(text(&view, cx), "中文~~完成~~");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("\n\n10. 父项");
    cx.simulate_keystrokes("enter tab");
    assert!(text(&view, cx).ends_with("父项\n    1. "));
    cx.simulate_keystrokes("shift-tab");
    assert!(
        text(&view, cx).ends_with("父项\n11. "),
        "{:?}",
        text(&view, cx)
    );
    cx.simulate_input("子项");
    cx.simulate_keystrokes("shift-enter");
    assert!(text(&view, cx).ends_with("11. 子项\n    "));
}

#[gpui::test]
fn ordered_list_delete_cut_insert_undo_and_save(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = "1. 一\n2. 二\n3. 三\n4. 四\n\n正文\n\n7. 后文";
    cx.simulate_input(raw);
    cx.simulate_keystrokes("cmd-up down home shift-down backspace");
    let after = "1. 一\n2. 三\n3. 四\n\n正文\n\n7. 后文";
    assert_eq!(text(&view, cx), after);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(text(&view, cx), after);
    cx.simulate_keystrokes("cmd-up end enter");
    cx.simulate_input("二");
    assert_eq!(text(&view, cx), raw);
    cx.simulate_keystrokes("cmd-up down home shift-down shift-down cmd-x");
    assert_eq!(text(&view, cx), "1. 一\n2. 四\n\n正文\n\n7. 后文");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "2. 二\n3. 三\n"
        )
    });
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&view, cx), raw);
    cx.simulate_keystrokes("cmd-up down home shift-end delete");
    let saved = "1. 一\n\n2. 三\n3. 四\n\n正文\n\n7. 后文";
    assert_eq!(text(&view, cx), saved);
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        saved
    );
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    assert_eq!(text(&view, cx), saved);
}

#[gpui::test]
fn ordered_list_empty_item_and_nested_siblings(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("1. 甲\n2. 乙\n3. 丙\n   1. a\n   2. b\n   3. c\n4. 丁");
    cx.simulate_keystrokes("cmd-up down end backspace backspace");
    assert_eq!(
        text(&view, cx),
        "1. 甲\n\n2. 丙\n   1. a\n   2. b\n   3. c\n3. 丁"
    );
    cx.simulate_keystrokes("cmd-down up up home shift-down delete");
    assert_eq!(text(&view, cx), "1. 甲\n\n2. 丙\n   1. a\n   2. c\n3. 丁");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(
        text(&view, cx),
        "1. 甲\n\n2. 丙\n   1. a\n   2. b\n   3. c\n3. 丁"
    );
}

#[gpui::test]
fn ordered_list_reverse_selection_and_line_delete(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = "8) 甲\n9) 乙\n10) 丙\n11) 丁";
    cx.simulate_input(raw);
    cx.simulate_keystrokes("cmd-down up home shift-up backspace");
    assert_eq!(text(&view, cx), "8) 甲\n9) 丙\n10) 丁");
    cx.simulate_keystrokes("cmd-z cmd-up down end cmd-backspace");
    assert_eq!(text(&view, cx), "8) 甲\n\n9) 丙\n10) 丁");
    cx.simulate_keystrokes("cmd-z cmd-up down home cmd-delete");
    assert_eq!(text(&view, cx), "8) 甲\n\n9) 丙\n10) 丁");
    cx.simulate_keystrokes("cmd-z cmd-up down end tab");
    assert_eq!(text(&view, cx), "8) 甲\n   1) 乙\n9) 丙\n10) 丁");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(text(&view, cx), raw);
}
