use super::{markdown_editing::note, *};
use crate::ui::live_markdown::FRAME;

#[gpui::test]
fn convert_subtrees(cx: &mut TestAppContext) {
    let raw = "- 父项\n  - 子项\n    续行\n- 另一项";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up end alt-cmd-7");
    assert_eq!(
        buffer(&view, win),
        "1. 父项\n   - 子项\n     续行\n2. 另一项"
    );
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn keep_checks(cx: &mut TestAppContext) {
    let raw = "- [x] 完成\n- 待办\n- [X] 已检查";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up down end alt-cmd-9");
    assert_eq!(buffer(&view, win), "- [x] 完成\n- [ ] 待办\n- [X] 已检查");
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.tasks.len(), 3));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn partial_conversion(cx: &mut TestAppContext) {
    let raw = "1. 甲\n2. 乙\n3. 丙\n4. 丁";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up down home shift-down shift-end alt-cmd-8");
    assert_eq!(buffer(&view, win), "1. 甲\n- 乙\n- 丙\n4. 丁");
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn shift_siblings(cx: &mut TestAppContext) {
    let raw = "1. 甲\n2. 乙\n3. 丙\n4. 丁";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    for keys in [
        "cmd-up down home shift-down shift-down",
        "cmd-down home shift-up shift-up",
        "cmd-up down home shift-down shift-end",
    ] {
        win.simulate_keystrokes(keys);
        win.simulate_keystrokes("tab");
        let nested = "1. 甲\n   1. 乙\n   2. 丙\n2. 丁";
        assert_eq!(buffer(&view, win), nested);
        win.run_until_parked();
        FRAME.with_borrow(|f| {
            assert_eq!(f.list_rows.len(), 4);
            assert_eq!(f.list_rows[0].2, f.list_rows[3].2);
            assert_eq!(f.list_rows[0].3, f.list_rows[1].2);
        });
        win.simulate_keystrokes("shift-tab");
        assert_eq!(buffer(&view, win), raw);
        win.simulate_keystrokes("cmd-z");
        assert_eq!(buffer(&view, win), nested);
        win.simulate_keystrokes("shift-cmd-z");
        assert_eq!(buffer(&view, win), raw);
    }
}

fn buffer(view: &gpui::Entity<Workspace>, win: &mut gpui::VisualTestContext) -> String {
    win.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
}

#[gpui::test]
fn parent_moves_with_children(cx: &mut TestAppContext) {
    let raw = "1. 甲\n2. 乙\n   - 孩子\n     续行\n3. 丙";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up down end tab");
    assert_eq!(
        buffer(&view, win),
        "1. 甲\n   1. 乙\n      - 孩子\n        续行\n2. 丙"
    );
    win.simulate_keystrokes("shift-tab");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn multiline_styles(cx: &mut TestAppContext) {
    let raw = "1. 甲\n2. 乙\n\n> 引用\n\n```\n源码\n```";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    for (key, marker) in [
        ("cmd-b", "**"),
        ("cmd-i", "*"),
        ("shift-cmd-x", "~~"),
        ("cmd-e", "`"),
    ] {
        win.simulate_keystrokes("cmd-a");
        win.simulate_keystrokes(key);
        assert_eq!(
            buffer(&view, win),
            format!(
                "1. {marker}甲{marker}\n2. {marker}乙{marker}\n\n> {marker}引用{marker}\n\n```\n源码\n```"
            )
        );
        win.simulate_keystrokes(key);
        assert_eq!(buffer(&view, win), raw);
    }
    win.simulate_keystrokes("cmd-a cmd-k");
    assert_eq!(
        buffer(&view, win),
        "1. [甲](https://)\n2. [乙](https://)\n\n> [引用](https://)\n\n```\n源码\n```"
    );
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_extra_highlight_and_baselines(cx: &mut TestAppContext) {
    let raw = "==重点==、`==代码==`、H<sub>2</sub>O、X<sup>2</sup>、\\==原文==";
    let (view, win, _repo) = note(cx, raw);
    win.run_until_parked();
    FRAME.with_borrow(|f| {
        let highlights = f
            .backgrounds
            .iter()
            .filter(|(r, _, _)| &raw[r.clone()] == "重点")
            .count();
        assert_eq!(highlights, 1);
        assert_eq!(f.scripts.len(), 2);
        assert!(f.scripts[0].1 > px(0.) && f.scripts[1].1 < px(0.));
    });
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up");
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), raw);
}
#[gpui::test]
fn markdown_extra_details(cx: &mut TestAppContext) {
    let raw = "开头\n\n<details>\n<summary>日期示例</summary>\n\n内部正文\n\n</details>\n\n尾部";
    let (view, win, repo) = note(cx, raw);
    let hit = |win: &mut gpui::VisualTestContext, label: &str| {
        win.update(|_, cx| {
            let offset = raw.find(label).unwrap();
            view.read(cx)
                .reader
                .read(cx)
                .range_rects(offset..offset + label.len())[0]
        })
    };
    let title = hit(win, "日期示例");
    let column = win.debug_bounds("markdown-column").unwrap();
    let disclosure = |win: &mut gpui::VisualTestContext, expanded| {
        // The editing panel has an inset. Compare the icon with its own
        // title and column in the current mode, never the previous layout.
        let title = hit(win, "日期示例");
        let left = if win.update(|_, cx| view.read(cx).tools.editing) {
            win.debug_bounds("markdown-live").unwrap().left()
        } else {
            column.left()
        };
        FRAME.with_borrow(|f| {
            assert_eq!(f.disclosures.len(), 1);
            let (icon, open) = f.disclosures[0];
            assert_eq!(open, expanded);
            assert!(icon.left() >= left && icon.right() < title.left());
            assert!(icon.size.width >= px(12.) && icon.size.height >= px(12.));
            icon.center()
        })
    };
    assert!(
        title.left() >= column.left() + px(16.),
        "disclosure marker needs space inside the clipped text column"
    );
    let tail = hit(win, "尾部");
    win.simulate_click(
        point(title.right() + px(50.), title.center().y),
        Modifiers::default(),
    );
    win.run_until_parked();
    assert_eq!(hit(win, "尾部"), tail, "blank space is not the summary");
    for _ in 0..2 {
        let at = disclosure(win, false);
        win.simulate_click(at, Modifiers::default());
        win.run_until_parked();
        disclosure(win, true);
        assert!(hit(win, "尾部").top() > tail.top() + px(10.));
        assert!(hit(win, "内部正文").size.width > px(2.));
        win.simulate_click(title.center(), Modifiers::default());
        win.run_until_parked();
        assert_eq!(hit(win, "尾部"), tail);
    }
    click(win, "source-lock");
    disclosure(win, true);
    assert!(hit(win, "尾部").top() > tail.top() + px(10.));
    let at = hit(win, "示例");
    win.simulate_click(
        point(at.left() + px(0.5), at.center().y),
        Modifiers::default(),
    );
    win.simulate_input("新");
    assert_eq!(buffer(&view, win), raw.replace("日期示例", "日期新示例"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
    click(win, "source-lock");
    win.run_until_parked();
    disclosure(win, false);
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    disclosure(win, false);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        raw
    );
}

#[gpui::test]
fn markdown_detail_panel_matches_code_without_actions(cx: &mut TestAppContext) {
    use crate::ui::live_markdown::CODE_PANEL;
    let raw =
        "```\n代码\n```\n\n<details>\n<summary>日期示例</summary>\n\n地方\n\n</details>\n\n正文";
    let (view, win, _repo) = note(cx, raw);
    CODE_PANEL.take();
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    let codes = CODE_PANEL.take();
    let code_end = codes.last().unwrap();
    let (title, body, closing) = FRAME.with_borrow(|f| {
        assert_eq!(f.detail_surfaces.len(), 6);
        for &(background, border) in &f.detail_surfaces {
            assert_eq!(background, code_end.background);
            assert_eq!(border, code_end.border_color);
        }
        let rows = &f.detail_panels;
        let last = rows.last().unwrap().1;
        assert_eq!(rows[0].1.size.height, code_end.bounds.size.height);
        assert_eq!(last.size.height, code_end.bounds.size.height);
        (f.disclosures[0].0, rows[3].1, last)
    });
    win.update(|_, cx| {
        let input = view.read(cx).reader.read(cx);
        let start = raw.find("地方").unwrap();
        let text = input.range_rects(start..start + "地方".len())[0];
        assert!(text.left() >= body.left() + px(16.));
        assert!(title.left() >= body.left() + px(16.));
    });
    win.simulate_click(
        point(closing.right() - px(38.), closing.center().y),
        Modifiers::default(),
    );
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw);
    let at = win.update(|_, cx| {
        let input = view.read(cx).reader.read(cx);
        let start = raw.find("地方").unwrap();
        input.range_rects(start..start + "地方".len())[0]
    });
    win.simulate_click(
        point(at.left() + px(0.5), at.center().y),
        Modifiers::default(),
    );
    win.simulate_input("新");
    assert_eq!(buffer(&view, win), raw.replace("地方", "新地方"));
}

#[gpui::test]
fn markdown_detail_panel_marks_both_edges_and_exits_at_eof(cx: &mut TestAppContext) {
    let raw =
        "前文\n\n<details>\n<summary>水电费</summary>\n\n水电费\n## 说明\n水电费\n\n</details>";
    let (view, win, repo) = note(cx, raw);
    let check = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        FRAME.with_borrow(|f| {
            let rows = &f.detail_panels;
            assert_eq!(rows.len(), 8, "{rows:?}");
            assert_eq!(rows[0].0, raw.find("<details>").unwrap());
            assert!(rows[0].2 && rows[7].3);
            assert_eq!(rows[7].0, raw.find("</details>").unwrap());
            for pair in rows.windows(2) {
                assert!((pair[0].1.bottom() - pair[1].1.top()).abs() < px(0.1));
                assert!(!pair[0].3 && !pair[1].2);
            }
            point(rows[7].1.right() - px(38.), rows[7].1.center().y)
        })
    };
    assert!(FRAME.with_borrow(|f| f.detail_panels.is_empty()));
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    let blank = check(win);
    win.simulate_click(blank, Modifiers::default());
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw);
    win.simulate_resize(size(px(900.), px(720.)));
    check(win);
    win.simulate_keystrokes("cmd-down enter enter");
    win.simulate_input("区外正文");
    let expected = format!("{raw}\n\n区外正文");
    assert_eq!(buffer(&view, win), expected);
    check(win);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    click(win, "source-lock");
    for open in [false, true, false] {
        win.run_until_parked();
        let at = FRAME.with_borrow(|f| {
            assert!(f.detail_panels.is_empty());
            assert_eq!(f.disclosures[0].1, open);
            f.disclosures[0].0.center()
        });
        win.update(|_, cx| {
            let input = view.read(cx).reader.read(cx);
            assert_eq!(
                input.visible_code_bytes(5, px(0.)..px(400.), 0).is_some(),
                open
            );
            assert!(input.visible_code_bytes(11, px(0.)..px(400.), 0).is_some());
        });
        win.simulate_click(at, Modifiers::default());
    }
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        expected
    );
}

#[gpui::test]
fn markdown_detail_panel_scroll_reuses_existing_blank_paragraph(cx: &mut TestAppContext) {
    let raw = format!(
        "<details>\n<summary>示例</summary>\n\n{}\n</details>\n\n",
        "折叠正文\n".repeat(65)
    );
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    let end_row = || FRAME.with_borrow(|f| f.detail_panels.iter().find(|r| r.3).map(|r| r.1));
    let pane = win.debug_bounds("markdown-live").unwrap();
    for dy in [-2500., 2500., -2500.] {
        win.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        assert_eq!(end_row().is_some(), dy < 0.);
    }
    for _ in 0..2 {
        let end = end_row().unwrap();
        let h = FRAME.with_borrow(|f| f.detail_panels[0].1.size.height);
        win.simulate_click(
            point(end.center().x, end.top() + h * 2.5),
            Modifiers::default(),
        );
        win.run_until_parked();
        assert_eq!(buffer(&view, win), raw);
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.reader.read(cx).cursor(), raw.len());
            assert!(!s.tools.modified);
        });
    }
    win.simulate_input("区外");
    assert_eq!(buffer(&view, win), format!("{raw}区外"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_detail_panel_nested_uses_the_matching_end(cx: &mut TestAppContext) {
    let raw = "<details>\n<summary>外层</summary>\n\n<details>\n<summary>内层</summary>\n\n正文\n\n</details>\n\n外层结尾\n\n</details>\n\n后文";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    win.run_until_parked();
    let blank = FRAME.with_borrow(|f| {
        let ends = f.detail_panels.iter().filter(|r| r.3).collect::<Vec<_>>();
        assert_eq!(ends.len(), 2);
        assert!(ends[0].1.bottom() < ends[1].1.top());
        f.detail_panels
            .iter()
            .find(|r| r.0 > ends[0].0)
            .unwrap()
            .1
            .center()
    });
    win.simulate_click(blank, Modifiers::default());
    win.simulate_input("独立段落");
    let text = buffer(&view, win);
    assert!(text.find("</details>").unwrap() < text.find("独立段落").unwrap());
    assert!(text.find("独立段落").unwrap() < text.find("外层结尾").unwrap());
    assert!(text.ends_with("</details>\n\n后文"));
    click(win, "markdown-toggle");
    assert_eq!(buffer(&view, win), text);
    click(win, "markdown-toggle");
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.detail_panels.iter().filter(|r| r.3).count(), 2));
}

#[gpui::test]
fn markdown_extra_details_after_typing_hides_every_body_line(cx: &mut TestAppContext) {
    let raw = "<details>\n<summary>日期示例</summary>\n\n选择 1 日、2 日、3 日，显示为 1 日至 3 日。\n\n- [ ] 内部任务\n\n</details>\n\n## 图表\n\n[说明](#图表)";
    let (view, win, repo) = note(cx, raw);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up down down home");
    win.simulate_input("地方");
    let edited = raw.replace("\n\n选择", "\n地方\n选择");
    assert_eq!(buffer(&view, win), edited);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    click(win, "source-lock");
    let check = |win: &mut gpui::VisualTestContext, expanded| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            let input = s
                .tools
                .split
                .as_ref()
                .map_or(&s.reader, |p| &p.reader)
                .read(cx);
            // A zero-height projection already returns no range rects. Check
            // the actual shaped rows that the input paints as well.
            let shaped = |row| input.visible_code_bytes(row, px(0.)..px(500.), 0).is_some();
            assert!(shaped(1) && shaped(9));
            for row in [2, 3, 5] {
                assert_eq!(shaped(row), expanded, "body row {row}");
            }
            let at = edited.find("说明").unwrap();
            let link = input.range_rects(at..at + "说明".len())[0];
            FRAME.with_borrow(|f| {
                assert_eq!(f.tasks.len(), usize::from(expanded));
                assert_eq!(f.disclosures[0].1, expanded);
                assert!(f.web_link.unwrap().contains(&link.center()));
                f.disclosures[0].0.center()
            })
        })
    };
    for split in [false, true] {
        if split {
            click(win, "markdown-split");
        }
        for expanded in [false, true, false, true] {
            let arrow = check(win, expanded);
            win.simulate_click(arrow, Modifiers::default());
        }
        check(win, false);
    }
    assert_eq!(buffer(&view, win), edited);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        edited
    );
}

#[gpui::test]
fn markdown_extra_details_open_inline_and_nested_preview(cx: &mut TestAppContext) {
    let raw = "<details open>\n<summary>外层</summary>\n\n<details open><summary>内层</summary>同一行的正文</details>\n\n</details>\n\n尾部";
    let (view, win, _repo) = note(cx, raw);
    let check = |states: &[bool]| {
        FRAME.with_borrow(|f| {
            let icons = &f.disclosures;
            assert_eq!(
                icons.iter().map(|(_, open)| *open).collect::<Vec<_>>(),
                states
            );
            icons[0].0.center()
        })
    };
    let at = raw.find("同一行的正文").unwrap();
    let body = win.update(|_, cx| {
        view.read(cx)
            .reader
            .read(cx)
            .range_rects(at..at + "同一行的正文".len())[0]
            .center()
    });
    win.simulate_click(body, Modifiers::default());
    win.run_until_parked();
    win.simulate_click(check(&[true, true]), Modifiers::default());
    win.run_until_parked();
    win.simulate_click(check(&[false]), Modifiers::default());
    win.run_until_parked();
    check(&[true, true]);
    click(win, "markdown-split");
    win.run_until_parked();
    let outer = check(&[true, true]);
    assert!(
        win.debug_bounds("markdown-split-preview")
            .unwrap()
            .contains(&outer)
    );
    win.simulate_click(outer, Modifiers::default());
    win.run_until_parked();
    check(&[false]);
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_extra_protect_structural_lines(cx: &mut TestAppContext) {
    let raw = "---\ntitle: 例子\n---\n\n章节\n======\n\n***\n\n正文\n\n[ref]: docs.md\n\n```\n# 代码\n```";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    for source in [false, true] {
        if source {
            click(win, "markdown-toggle");
        }
        win.simulate_keystrokes("cmd-a cmd-b");
        assert_eq!(
            buffer(&view, win),
            raw.replace("正文", "**正文**").replace("章节", "**章节**")
        );
        win.simulate_keystrokes("cmd-z");
        assert_eq!(buffer(&view, win), raw);
    }
}

#[gpui::test]
fn markdown_extra_task_caret(cx: &mut TestAppContext) {
    let (view, win, _repo) = note(cx, "- 普通\n- 同级");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up end alt-cmd-9");
    win.simulate_input("项");
    assert_eq!(buffer(&view, win), "- [ ] 普通项\n- [ ] 同级");
}

#[gpui::test]
fn markdown_large_buffer_uses_only_live_projection(cx: &mut TestAppContext) {
    let raw = format!(
        "# 大篇幅\n\n- [ ] 开始\n\n{}",
        "示例文档，换行与内容。\n\n".repeat(1100)
    );
    assert!(raw.len() > 32768);
    let (view, win, _repo) = note(cx, &raw);
    for step in 0..2 {
        if step > 0 {
            click(win, "markdown-toggle");
            click(win, "markdown-toggle");
        }
        poll_until(&view, win, |state| {
            state.tools.live_task.is_none() && state.tools.live.is_some()
        });
        win.run_until_parked();
        assert_eq!(buffer(&view, win), raw);
        FRAME.with_borrow(|f| assert_eq!(f.tasks.len(), 1));
        win.update(|_, cx| {
            assert!(
                view.read(cx).rendered.as_ref().unwrap().is_empty(),
                "unexpected second preview buffer"
            )
        });
    }
}

// macOS footprint includes the virtual window, test repository and text
// system. Report in a standalone process, never assert a device-specific cap.
#[cfg(target_os = "macos")]
#[gpui::test]
fn markdown_projection_memory_sample(cx: &mut TestAppContext) {
    if std::env::var_os("ALULA_MARKDOWN_BENCH").is_none() {
        return;
    }
    let sample = |stage| memory_sample(stage, std::process::id());
    let raw = format!("[TOC]\n\n# 说明\n\n{}", "短行内容\n".repeat(20000));
    sample("before");
    let (view, win, _repo) = note(cx, &raw);
    poll_until(&view, win, |s| {
        s.tools.live_task.is_none() && s.tools.live.is_some()
    });
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.toc.len(), 1));
    sample("rendered");
    click(win, "markdown-split");
    win.run_until_parked();
    sample("split");
    click(win, "markdown-split");
    for _ in 0..2 {
        win.update(|w, _| w.refresh());
        win.run_until_parked();
    }
    sample("closed");
    assert_eq!(buffer(&view, win), raw);
}

#[gpui::test]
fn markdown_inline_details_long_body(cx: &mut TestAppContext) {
    check_inline_details(cx, &"长段落内容".repeat(26), false);
}

#[gpui::test]
fn markdown_inline_details_breaks_and_image(cx: &mut TestAppContext) {
    use base64::Engine;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(96, 80)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(png.get_ref());
    let body = format!("<br>下一行<br><img width='96' src='data:image/png;base64,{data}'>");
    check_inline_details(cx, &body, true);
}

fn check_inline_details(cx: &mut TestAppContext, body: &str, image: bool) {
    let title = if image { "图片<br>示例" } else { "示例" };
    let text = format!("<details><summary>{title}</summary>{body}正文末尾</details>\n\n下段");
    let (view, win, _repo) = note(cx, &text);
    let rects = |win: &mut gpui::VisualTestContext, label: &str| {
        let start = text.find(label).unwrap();
        win.update(|_, cx| {
            view.read(cx)
                .reader
                .read(cx)
                .range_rects(start..start + label.len())
        })
    };
    let toggle = |win: &mut gpui::VisualTestContext, open: bool| {
        let arrow = FRAME.with_borrow(|f| {
            let (arrow, expanded) = f.disclosures[0];
            assert_eq!(expanded, open);
            assert_eq!(f.images.len(), usize::from(open && image));
            arrow.center()
        });
        let target = if open {
            arrow
        } else {
            rects(win, "示例")[0].center()
        };
        win.simulate_click(target, Modifiers::default());
        win.run_until_parked();
        FRAME.with_borrow(|f| assert_eq!(f.disclosures[0].1, !open));
    };
    for _ in 0..2 {
        assert!(
            rects(win, "正文末尾").is_empty(),
            "hidden body retained glyphs"
        );
        let title = rects(win, "示例")[0];
        let tail = rects(win, "下段")[0];
        assert!(tail.top() <= title.top() + title.size.height * 2. + px(1.));
        toggle(win, false);
        if image {
            poll_until(&view, win, |_| {
                FRAME.with_borrow(|f| f.images.first().is_some_and(|r| r.size.height >= px(79.)))
            });
        }
        assert!(rects(win, "正文末尾")[0].top() > title.top());
        assert!(rects(win, "下段")[0].top() > tail.top());
        toggle(win, true);
    }
    click(win, "source-lock");
    assert!(!rects(win, "正文末尾").is_empty());
    assert_eq!(buffer(&view, win), text);
}
