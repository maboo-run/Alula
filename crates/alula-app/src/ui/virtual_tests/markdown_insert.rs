use super::{markdown_editing::note, *};
use crate::ui::live_markdown;
use gpui::{Entity, VisualTestContext};

fn open(win: &mut VisualTestContext) {
    win.run_until_parked();
    click(win, "block-handle");
    win.simulate_keystrokes("down down right");
    win.run_until_parked();
}

fn insert(win: &mut VisualTestContext, label: &'static str) {
    open(win);
    let menu = win.debug_bounds("bounded-submenu").unwrap();
    let item = win
        .debug_bounds(label)
        .unwrap_or_else(|| panic!("missing {label}"));
    if item.bottom() > menu.bottom() {
        win.simulate_event(ScrollWheelEvent {
            position: menu.center(),
            delta: ScrollDelta::Pixels(point(px(0.), menu.center().y - item.center().y)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    }
    assert!(
        menu.contains(&win.debug_bounds(label).unwrap().center()),
        "{label} {menu:?} {item:?} {:?}",
        win.debug_bounds(label)
    );
    click(win, label);
    win.run_until_parked();
}

fn check(view: &Entity<Workspace>, win: &mut VisualTestContext, expected: &str, selected: &str) {
    win.update(|_, cx| {
        let input = view.read(cx).reader.read(cx);
        assert_eq!(input.value().as_str(), expected);
        assert_eq!(&expected[input.code_selection()], selected);
    });
}

#[gpui::test]
fn markdown_insert_selection_toggle_and_undo(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, "水2");
    click(win, "source-lock");
    for (label, expected) in [
        ("上标", "水<sup>2</sup>"),
        ("下标", "水<sub>2</sub>"),
        ("高亮", "水==2=="),
        ("Wiki 链接", "水[[2]]"),
    ] {
        win.simulate_keystrokes("cmd-down shift-left");
        insert(win, label);
        check(&view, win, expected, "2");
        insert(win, label);
        check(&view, win, "水2", "2");
        win.simulate_keystrokes("cmd-z");
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), expected));
        win.simulate_keystrokes("cmd-z");
    }
    win.simulate_keystrokes("cmd-down");
    insert(win, "上标");
    win.simulate_input("平方");
    check(&view, win, "水2<sup>平方</sup>", "");
}

#[gpui::test]
fn markdown_insert_wrap_details_and_save(cx: &mut TestAppContext) {
    let raw = "第一行\n标题";
    let (view, win, repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    insert(win, "高亮");
    let marked = "==第一行==\n==标题==";
    check(&view, win, marked, marked);
    insert(win, "折叠区");
    let folded = format!("<details>\n<summary>标题</summary>\n\n{marked}\n\n</details>");
    check(&view, win, &folded, "标题");
    win.simulate_input("日期示例");
    let edited = folded.replacen("标题", "日期示例", 1);
    check(&view, win, &edited, "");
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    click(win, "source-lock");
    win.run_until_parked();
    let arrow = live_markdown::FRAME.with_borrow(|f| {
        assert!(!f.disclosures[0].1);
        f.disclosures[0].0.center()
    });
    win.simulate_click(arrow, Modifiers::default());
    win.run_until_parked();
    live_markdown::FRAME.with_borrow(|f| assert!(f.disclosures[0].1));
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        edited
    );
}

#[gpui::test]
fn markdown_insert_reference_and_break_preserve_neighbors(cx: &mut TestAppContext) {
    let raw = "前文\n\n甲乙丙\n\n[ref1]: page.md";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    for (label, middle, selected) in [
        (
            "引用式链接",
            "甲[乙][ref2]丙\n\n[ref2]: https://",
            "https://",
        ),
        ("强制换行", "甲乙\\\n丙", ""),
    ] {
        win.simulate_keystrokes("cmd-up down down home right shift-right");
        insert(win, label);
        check(&view, win, &raw.replace("甲乙丙", middle), selected);
        win.simulate_keystrokes("cmd-z");
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
    }
}

#[gpui::test]
fn markdown_insert_structures_scroll_and_keyboard(cx: &mut TestAppContext) {
    let raw = "上文[^1]\n\n[^1]: 说明\n\n尾段";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_resize(size(px(980.), px(500.)));
    for (label, suffix, selected) in [
        ("脚注", "[^2]\n\n[^2]: 脚注内容", "脚注内容"),
        ("目录", "\n\n[TOC]", ""),
        ("定义列表", "\n\n术语\n: 释义", "术语"),
    ] {
        win.simulate_keystrokes("cmd-down");
        insert(win, label);
        check(&view, win, &format!("{raw}{suffix}"), selected);
        win.simulate_keystrokes("cmd-z");
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
    }
    win.simulate_keystrokes("cmd-down");
    open(win);
    assert!(win.debug_bounds("合并单元格表格").is_none());
    assert!(win.debug_bounds("table-merge").is_none());
    let pane = win.debug_bounds("markdown-live").unwrap();
    win.simulate_click(
        point(pane.right() - px(10.), pane.center().y),
        Modifiers::default(),
    );
    win.simulate_keystrokes("cmd-down");
    open(win);
    win.simulate_keystrokes("up");
    win.run_until_parked();
    let last = win.debug_bounds("定义列表").unwrap();
    assert!(
        win.debug_bounds("bounded-submenu")
            .unwrap()
            .contains(&last.center())
    );
    win.simulate_keystrokes("enter");
    win.run_until_parked();
    check(&view, win, &format!("{raw}\n\n术语\n: 释义"), "术语");
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
}
