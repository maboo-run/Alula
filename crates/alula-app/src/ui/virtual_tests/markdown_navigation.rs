use super::{compare::git, markdown_editing::note, *};
use gpui::{Entity, VisualTestContext};
use std::path::Path;

fn follow(view: &Entity<Workspace>, win: &mut VisualTestContext, source: &str, label: &str) {
    let offset = source.find(label).unwrap();
    let area = win.update(|_, cx| {
        let reader = view.read(cx).reader.read(cx);
        reader.range_rects(offset..offset + label.len())[0]
    });
    assert!(area.size.width > px(0.), "invisible link {label}");
    win.simulate_click(area.center(), Modifiers::default());
    win.run_until_parked();
}

fn at(view: &Entity<Workspace>, win: &mut VisualTestContext, path: &str, byte: usize) {
    win.run_until_parked();
    win.update(|_, cx| {
        let state = view.read(cx);
        assert_eq!(state.selected.as_deref(), Some(Path::new(path)));
        assert!(state.rendered.is_some(), "{}", state.status);
        assert_eq!(state.reader.read(cx).cursor(), byte, "{}", state.status);
        let reader = state.reader.read(cx);
        let (first, edges) = reader.visible_code_rows().unwrap();
        assert!(
            (first..first + edges.len() - 1).contains(&(reader.cursor_position().line as usize))
        );
    });
}

#[gpui::test]
fn markdown_navigation_heading_reference_and_history(cx: &mut TestAppContext) {
    let text = format!(
        "\u{feff}# 起点\r\n\r\n[定位](#入门-test-1) · [官网][site] · [不存在](#没有)\r\n\r\n[site]: https://example.org\r\n\r\n## 入门 TEST\r\n\r\n```md\r\n## 入门 Test\r\n```\r\n\r\n{}入门 **Test**\r\n---\r\n\r\n{}",
        "说明\r\n\r\n".repeat(40),
        "结束\r\n\r\n".repeat(15),
    );
    let (view, win, repo) = note(cx, &text);
    follow(&view, win, &text, "官网");
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
    follow(&view, win, &text, "不存在");
    win.update(|_, cx| assert!(view.read(cx).status.contains("标题")));
    follow(&view, win, &text, "定位");
    let heading = text.find("入门 **").unwrap();
    at(&view, win, "writing.md", heading);
    click(win, "navigate-back");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).cursor() < heading));
    click(win, "navigate-forward");
    at(&view, win, "writing.md", heading);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn markdown_navigation_relative_wiki_and_missing(cx: &mut TestAppContext) {
    let text = "[相对链接](./文档%20A.md#%E5%BC%80%E5%A7%8B)\n\n[[文档 A#开始|知识库]]\n\n[坏链接](./文档%20A.md#没有)\n\n[越界](../out.md)\n\n[源文件](./a.go)";
    let (view, win, repo) = note(cx, text);
    let other = "# 指南\n\n## 开始\n\n说明";
    std::fs::write(repo.path().join("文档 A.md"), other).unwrap();
    let status = git(repo.path(), &["status", "--porcelain"]);
    follow(&view, win, text, "越界");
    win.update(|_, cx| assert!(view.read(cx).status.contains("项目")));
    follow(&view, win, text, "坏链接");
    poll_until(&view, win, |s| s.status.contains("标题"));
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).selected.as_deref(),
            Some(Path::new("writing.md"))
        )
    });
    for label in ["相对链接", "知识库"] {
        follow(&view, win, text, label);
        poll_until(&view, win, |s| {
            s.selected.as_deref() == Some(Path::new("文档 A.md"))
        });
        at(&view, win, "文档 A.md", other.find("开始").unwrap());
        click(win, "navigate-back");
        poll_until(&view, win, |s| {
            s.selected.as_deref() == Some(Path::new("writing.md"))
        });
    }
    follow(&view, win, text, "源文件");
    poll_until(&view, win, |s| {
        s.selected.as_deref() == Some(Path::new("a.go"))
    });
    win.update(|_, cx| assert!(view.read(cx).rendered.is_none()));
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), status);
}

#[gpui::test]
fn markdown_navigation_footnote_returns_to_reference(cx: &mut TestAppContext) {
    let text = format!(
        "说明[^note]\n\n{}[^note]: 注释正文",
        "中间内容\n\n".repeat(45)
    );
    let (view, win, _) = note(cx, &text);
    follow(&view, win, &text, "note");
    at(&view, win, "writing.md", text.rfind("[^note]").unwrap());
    let offset = text.rfind("note").unwrap();
    let area = win.update(|_, cx| {
        view.read(cx)
            .reader
            .read(cx)
            .range_rects(offset..offset + 4)[0]
    });
    win.simulate_click(area.center(), Modifiers::default());
    at(&view, win, "writing.md", text.find("[^note]").unwrap());
}

#[gpui::test]
fn markdown_navigation_toc_click_switch_reopen(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let text = format!(
        "# 文档\n\n[TOC]\n\n```md\n[TOC]\n# 代码\n```\n\n{}## 终点\n\n{}",
        "中间段落\n\n".repeat(40),
        "结尾段落\n\n".repeat(15),
    );
    let (view, win, repo) = note(cx, &text);
    let toc = |win: &mut VisualTestContext| {
        win.run_until_parked();
        FRAME.with_borrow(|f| {
            assert_eq!(f.toc.len(), 2);
            assert_eq!(f.toc[0].0, "文档");
            assert_eq!(f.toc[1].0, "终点");
            assert!(f.toc[1].1.left() > f.toc[0].1.left());
            f.toc[1].1
        })
    };
    let entry = toc(win);
    let blank = point(entry.right() + px(90.), entry.center().y);
    win.simulate_click(blank, Modifiers::default());
    assert_eq!(toc(win), entry);
    win.simulate_click(entry.center(), Modifiers::default());
    at(&view, win, "writing.md", text.find("终点").unwrap());
    click(win, "navigate-back");
    toc(win);
    click(win, "source-lock");
    win.run_until_parked();
    FRAME.with_borrow(|f| assert!(f.toc.is_empty()));
    click(win, "source-lock");
    toc(win);
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    toc(win);
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    toc(win);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn markdown_navigation_toc_shapes_visible_rows_only(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let chapters = (0..500)
        .map(|i| format!("## 第{i}章\n\n"))
        .collect::<String>();
    let text = format!("[TOC]\n\n{chapters}");
    let (view, win, _repo) = note(cx, &text);
    let area = win.debug_bounds("markdown-column").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -area.size.height * 2.)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let (label, entry) = FRAME.with_borrow(|f| {
        assert!((3..90).contains(&f.toc.len()), "{}", f.toc.len());
        assert_ne!(f.toc[0].0, "第0章");
        f.toc[2].clone()
    });
    win.simulate_mouse_down(
        entry.center(),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    win.run_until_parked();
    FRAME.with_borrow(|frame| assert_eq!(frame.toc[2].1, entry));
    win.simulate_mouse_up(
        entry.center(),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    at(&view, win, "writing.md", text.find(&label).unwrap());
}

#[gpui::test]
fn markdown_ux_nested_quote_indents_and_source(cx: &mut TestAppContext) {
    let text =
        "\u{feff}> 一级\r\n> > 二级\r\n>>> 三级 **加粗**\r\n> > 退回\r\n> \\> 字面\r\n\r\n末段";
    let (view, win, _) = note(cx, text);
    let rect = |win: &mut VisualTestContext, label: &str| {
        win.run_until_parked();
        win.update(|_, cx| {
            let at = text.find(label).unwrap();
            view.read(cx)
                .reader
                .read(cx)
                .range_rects(at..at + label.len())[0]
        })
    };
    let marker_width = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            let at = text.find(">>>").unwrap();
            view.read(cx)
                .reader
                .read(cx)
                .range_rects(at..at + 3)
                .first()
                .map_or(px(0.), |b| b.size.width)
        })
    };
    for editing in [false, true] {
        if editing {
            click(win, "source-lock");
            win.simulate_keystrokes("cmd-down");
        }
        let first = rect(win, "一级").left();
        crate::ui::live_markdown::FRAME
            .with_borrow(|f| assert_eq!(f.quote_depths, [1, 2, 3, 2, 1]));
        let second = rect(win, "二级").left();
        let third = rect(win, "三级").left();
        assert!(second >= first + px(10.) && third >= second + px(10.));
        assert_eq!(second, rect(win, "退回").left());
        assert!(rect(win, "字面").left() > first);
        assert!(marker_width(win) < px(1.));
    }
    let at = rect(win, "三级");
    win.simulate_click(
        point(at.left() + px(0.5), at.center().y),
        Modifiers::default(),
    );
    assert!(marker_width(win) > px(8.));
    win.simulate_input("新");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_ref(),
            text.replace("三级", "新三级")
        )
    });
    win.simulate_keystrokes("cmd-z cmd-down");
    assert!(marker_width(win) < px(1.));
    click(win, "markdown-toggle");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), text));
}

#[gpui::test]
fn markdown_ux_reference_rows_only_visible_at_caret(cx: &mut TestAppContext) {
    let text = "[官网][site]\n\n[site]: https://example.org\n  \"示例站点\"\n[next]: #另一个\n\n[^note]: 注释\n\n```md\n[id]: url\n```\n\n末段";
    let (view, win, _) = note(cx, text);
    let check = |win: &mut VisualTestContext, active: Option<usize>| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            let reader = s
                .tools
                .split
                .as_ref()
                .map_or(&s.reader, |p| &p.reader)
                .read(cx);
            let visible = |row| {
                reader
                    .visible_code_bytes(row, px(0.)..px(600.), 0)
                    .is_some()
            };
            assert!(visible(0) && visible(6) && visible(9));
            for row in 2..=4 {
                assert_eq!(
                    visible(row),
                    active == Some(row),
                    "row {row}, active {active:?}"
                );
            }
        });
    };
    check(win, None);
    follow(&view, win, text, "官网");
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    check(win, None);
    win.simulate_keystrokes("cmd-up down end right");
    check(win, Some(2));
    win.simulate_keystrokes("end right");
    check(win, Some(3));
    win.simulate_keystrokes("home left");
    check(win, Some(2));
    win.simulate_keystrokes("cmd-down");
    check(win, None);
    click(win, "markdown-toggle");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), text));
    click(win, "markdown-split");
    check(win, None);
}

#[gpui::test]
fn markdown_ux_disclosures_read_live_split_and_reopen(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let text = "---\ntitle: 标题\n---\n\n> [!EXAMPLE]- 自定义标题\n> 隐藏内容\n> > 内层\n\n> [!INFO]+ 展开标题\n> 可见内容\n\n末段";
    let (view, win, repo) = note(cx, text);
    let check = |win: &mut VisualTestContext, expected: [bool; 3]| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            let reader = s
                .tools
                .split
                .as_ref()
                .map_or(&s.reader, |p| &p.reader)
                .read(cx);
            let visible = |row| {
                reader
                    .visible_code_bytes(row, px(0.)..px(600.), 0)
                    .is_some()
            };
            assert!(visible(0) && visible(4) && visible(8) && visible(11));
            for (row, want) in [
                (1, expected[0]),
                (5, expected[1]),
                (6, expected[1]),
                (9, expected[2]),
            ] {
                assert_eq!(visible(row), want, "row {row} {expected:?}");
            }
            FRAME.with_borrow(|f| {
                assert_eq!(
                    f.disclosures
                        .iter()
                        .map(|(_, open)| *open)
                        .collect::<Vec<_>>(),
                    expected
                );
                f.disclosures
                    .iter()
                    .map(|(b, _)| b.center())
                    .collect::<Vec<_>>()
            })
        })
    };
    let initial = [true, false, true];
    for mode in ["read", "edit", "split"] {
        if mode == "edit" {
            click(win, "source-lock");
            win.simulate_keystrokes("cmd-down");
        } else if mode == "split" {
            click(win, "source-lock");
            click(win, "markdown-split");
        }
        for i in [0, 1, 2, 1] {
            let at = check(win, initial)[i];
            win.simulate_click(at, Modifiers::default());
            let mut reversed = initial;
            reversed[i] = !reversed[i];
            let at = check(win, reversed)[i];
            win.simulate_click(at, Modifiers::default());
        }
        check(win, initial);
        if mode == "read" {
            let right = win.debug_bounds("markdown-column").unwrap().right();
            let blank = point(right - px(40.), check(win, initial)[1].y);
            win.simulate_click(blank, Modifiers::default());
            check(win, initial);
            FRAME.with_borrow(|f| {
                assert_eq!(f.alerts[0].0, "自定义标题");
                assert_eq!(f.alerts[1].0, "展开标题");
            });
            follow(&view, win, text, "自定义标题");
            check(win, [true, true, true]);
            follow(&view, win, text, "自定义标题");
            check(win, initial);
        }
        if mode == "edit" {
            follow(&view, win, text, "自定义标题");
            check(win, initial);
            win.simulate_keystrokes("end right");
            let arrow = check(win, [true, true, true])[1];
            win.simulate_click(arrow, Modifiers::default());
            check(win, initial);
            win.update(|_, cx| {
                assert_eq!(
                    view.read(cx).reader.read(cx).cursor(),
                    text.find("\n> 隐藏内容").unwrap()
                )
            });
            follow(&view, win, text, "标题");
            win.simulate_keystrokes("end");
            win.simulate_input("新");
            win.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().contains("标题新")));
            win.simulate_keystrokes("cmd-z cmd-down");
            check(win, initial);
        }
    }
    click(win, "markdown-split");
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    check(win, initial);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        text
    );
}

#[gpui::test]
fn markdown_ux_alert_icons_across_themes_scroll_and_edit(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    use alula_platform::Theme;
    let source = format!(
        "{}{}",
        ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION", "INFO"]
            .map(|name| format!("> [!{name}]\n> 说明\n\n"))
            .concat(),
        "段落\n\n".repeat(55)
    );
    let (view, win, _) = note(cx, &source);
    let mut previous = Vec::new();
    for mode in [Theme::Light, Theme::Dark, Theme::Light] {
        win.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.settings.theme = mode;
                s.apply_theme(w, cx);
            })
        });
        win.run_until_parked();
        FRAME.with_borrow(|f| {
            assert_eq!(f.alert_icons.len(), 6);
            for (i, &(icon, left, title)) in f.alert_icons.iter().enumerate() {
                assert!(left + px(14.) < title);
                if i < 5 {
                    assert!(f.alert_icons[..i].iter().all(|(prev, _, _)| *prev != icon));
                }
            }
            for ((_, old), (_, new)) in previous.iter().zip(&f.alerts) {
                assert_ne!(old, new);
            }
            previous = f.alerts.clone();
        });
    }
    let area = win.debug_bounds("markdown-column").unwrap();
    for dy in [-850., 850.] {
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        FRAME.with_borrow(|f| assert_eq!(f.alert_icons.is_empty(), dy < 0.));
    }
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up");
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.alert_icons.len(), 5));
    win.simulate_keystrokes("down");
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.alert_icons.len(), 6));
}

#[gpui::test]
fn markdown_ux_folded_blocks_survive_unrelated_typing_and_undo(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::FRAME;
    let source = "---\ntitle: 初始\n---\n\n> [!EXAMPLE]- 例子\n> 正文\n\n段末";
    let (view, win, _repo) = note(cx, source);
    let state = |win: &mut VisualTestContext, modes: [bool; 2]| {
        win.run_until_parked();
        FRAME.with_borrow(|f| {
            assert_eq!(
                f.disclosures
                    .iter()
                    .map(|(_, open)| *open)
                    .collect::<Vec<_>>(),
                modes
            );
            [f.disclosures[0].0.center(), f.disclosures[1].0.center()]
        })
    };
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    let yaml = state(win, [true, false])[0];
    win.simulate_click(yaml, Modifiers::default());
    let callout = state(win, [false, false])[1];
    win.simulate_click(callout, Modifiers::default());
    state(win, [false, true]);
    win.simulate_input("新增");
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().ends_with("段末新增")));
    state(win, [false, true]);
    win.simulate_keystrokes("cmd-z");
    state(win, [false, true]);
    click(win, "source-lock");
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    state(win, [true, false]);
}
