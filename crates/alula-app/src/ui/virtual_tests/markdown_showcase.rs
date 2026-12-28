//! Run the file shipped with the manual through the actual workbench.
use super::*;
use crate::ui::live_markdown::{self, SHOWCASE, figures::DRAWN_FIGURES};
use markdown::mdast::Node;
use std::collections::BTreeSet;

// Read mode and edit mode now paint the same canvas. Observe its current
// painted bounds instead of querying stale TextView element selectors.
fn picture(index: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
    live_markdown::FRAME.with_borrow(|f| f.images.get(index).copied())
}

#[gpui::test]
fn alula_showcase_read_scroll_and_save(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let path = repo.path().join("showcase.md");
    std::fs::write(&path, SHOWCASE).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some() && !s.busy);
    let preview = cx.update(|_, cx| view.read(cx).rendered.clone().unwrap());
    for visible in [
        "🚀",
        "![](alula-0)",
        "排版备注",
        "<article class=\"draft\">",
        ":rocket: $x^2$",
    ] {
        assert!(preview.contains(visible), "missing {visible}");
    }
    assert!(!preview.contains("../resources/alula.png") && !preview.contains("<span>"));
    let header = live_markdown::FRAME.with_borrow(|f| f.tables[0].0);
    assert!(header.size.width <= cx.debug_bounds("markdown-column").unwrap().size.width);

    let ast = markdown::to_mdast(SHOWCASE, &live_markdown::options()).unwrap();
    let expected: BTreeSet<_> = ast
        .children()
        .unwrap()
        .iter()
        .filter_map(|n| match n {
            Node::Math(_) => Some(n.position().unwrap().start.offset),
            Node::Code(c)
                if matches!(
                    c.lang.as_deref(),
                    Some("mermaid" | "math" | "flowchart" | "vega-lite")
                ) =>
            {
                Some(n.position().unwrap().start.offset)
            }
            _ => None,
        })
        .collect();
    assert_eq!(expected.len(), 13);
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-up");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    assert!(cx.debug_bounds("markdown-table-insert").is_none());
    assert!(cx.debug_bounds("input-scrollbar").is_none());
    // Force fresh frames after asynchronous image loads. A bitmap existing
    // in the cache alone doesn't prove that it reached the painted viewport.
    DRAWN_FIGURES.take();
    live_markdown::BLOCKS.take();
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    let header_row = SHOWCASE.lines().position(|s| s.starts_with('|')).unwrap();
    assert_hidden_table_separator(&view, cx, header_row);
    let step = area.size.height * 0.7;
    let passes = (SHOWCASE.lines().count() as f32 * 36. / f32::from(step)).ceil() as usize;
    for _ in 0..passes {
        cx.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), -step)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    }
    assert_eq!(DRAWN_FIGURES.take(), expected);
    let seen = live_markdown::BLOCKS.take();
    assert!(
        seen.centered_header && seen.bullet && seen.quote && seen.rule && seen.code,
        "{seen:?}"
    );
    cx.simulate_click(area.center(), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).cursor() > SHOWCASE.len() / 2));
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("续写");
    cx.simulate_keystrokes("cmd-z");
    click(cx, "markdown-toggle");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), SHOWCASE));
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("复核完毕");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        format!("{SHOWCASE}复核完毕")
    );
}

#[gpui::test]
fn alula_showcase_syntax_in_both_themes(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let ast = markdown::to_mdast(SHOWCASE, &live_markdown::options()).unwrap();
    for mode in [alula_platform::Theme::Light, alula_platform::Theme::Dark] {
        cx.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.settings.theme = mode;
                s.apply_theme(w, cx);
            });
            let mut languages = BTreeSet::new();
            for node in ast.children().unwrap() {
                let Node::Code(code) = node else { continue };
                let lang = code.lang.as_deref().unwrap_or_default();
                if matches!(lang, "mermaid" | "math" | "flowchart" | "vega-lite") {
                    continue;
                }
                let colors =
                    live_markdown::syntax::styles(lang, &code.value, &cx.theme().highlight_theme);
                if code.value.is_empty() || matches!(lang, "" | "alula-example") {
                    assert!(colors.is_empty(), "{lang}");
                    continue;
                }
                let mut end = 0;
                let mut palette = Vec::new();
                for (range, style) in colors {
                    assert!(
                        range.start >= end && !code.value.get(range.clone()).unwrap().is_empty(),
                        "{lang}"
                    );
                    end = range.end;
                    if let Some(color) = style.color
                        && !palette.contains(&color)
                    {
                        palette.push(color);
                    }
                }
                assert!(palette.len() >= 2, "{mode:?} {lang}: {palette:?}");
                languages.insert(lang);
            }
            assert_eq!(
                languages,
                BTreeSet::from([
                    "SQL",
                    "rust",
                    "python",
                    "typescript",
                    "javascript",
                    "java",
                    "go",
                    "c++",
                    "bash",
                    "json",
                    "yaml",
                    "toml",
                    "html",
                    "css"
                ])
            );
        });
    }
}

#[gpui::test]
fn alula_showcase_paste_resize_and_type(cx: &mut TestAppContext) {
    use live_markdown::CARET_ROWS;
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(SHOWCASE.to_owned())));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), SHOWCASE));
    // Exercise wrapped lines at the bottom of a narrower column. Scrolling
    // to the end must stay stable over subsequent frames, including deletion.
    cx.simulate_resize(size(px(1000.), px(720.)));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-down");
    let paragraph = "完成一次校对，再检查文末输入。".repeat(6);
    cx.simulate_input(&paragraph);
    cx.run_until_parked();
    let viewport = cx.debug_bounds("markdown-live").unwrap();
    let bottom = *CARET_ROWS.take().last().unwrap();
    assert!(bottom > viewport.bottom() - px(52.) && bottom < viewport.bottom());
    for key in ["x", "y", "backspace", "backspace"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        let rows = CARET_ROWS.take();
        assert!(
            !rows.is_empty() && rows.iter().all(|y| (*y - bottom).abs() < px(1.)),
            "{key} {bottom:?} {rows:?}"
        );
    }
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        format!("{SHOWCASE}{paragraph}")
    );
}

const CHARTS: &str = r#"```vega-lite
{"data":{"values":[{"x":"A","y":1},{"x":"B","y":2}]},"mark":"bar","encoding":{"x":{"field":"x","type":"nominal"},"y":{"field":"y","type":"quantitative"}}}
```

```mermaid
flowchart LR
A --> B
```

$$
x^2
$$

公式 $a+b$"#;

#[gpui::test]
fn alula_figures_stay_rendered_during_table_composition(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    use live_markdown::{CODE_PANEL, inline::DRAWN_INLINE};
    let (view, cx) = workspace(cx);
    // Keep all three full-size figures and the inline formula in view at once.
    cx.simulate_resize(size(px(1400.), px(1600.)));
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    let raw = format!(
        "| 地方 | 项目 | 备注 |\n| --- | --- | --- |\n| 水电费<br>水电费 |  |  |\n|  |  |  |\n\n{CHARTS}\n\n正文"
    );
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.clone())));
    cx.simulate_keystrokes("cmd-v cmd-up");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.left() + px(50.), area.top() + px(87.)),
        Modifiers::default(),
    );
    cx.run_until_parked();
    let reader = cx.update(|_, cx| view.read(cx).reader.clone());
    let check = |cx: &mut gpui::VisualTestContext, value: &str| {
        cx.run_until_parked();
        let text = cx.update(|_, cx| reader.read(cx).value());
        assert_eq!(
            text.as_str(),
            raw.replace("|  |  |  |", &format!("| {value} |  |  |"))
        );
        let expected = ["```vega-lite", "```mermaid", "$$"].map(|key| text.find(key).unwrap());
        // A key-down may repaint the previous value before the text edit.
        let drawn = DRAWN_FIGURES.take();
        assert!(
            expected.iter().all(|start| drawn.contains(start)),
            "输入 {value:?} 后的实际绘制 {drawn:?}, 预期 {expected:?}"
        );
        assert_eq!(DRAWN_INLINE.take(), text.find("$a+b$"));
        assert!(
            CODE_PANEL.take().is_empty(),
            "图表在输入 {value:?} 时露出了源码"
        );
    };
    let reset = || {
        DRAWN_FIGURES.take();
        CODE_PANEL.take();
        DRAWN_INLINE.take();
    };
    reset();
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    check(cx, "");
    for preedit in ["s", "s'd", "s'd'f", "s", "", "shui", "shui'dian'fei"] {
        reset();
        cx.update(|w, cx| {
            reader.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, preedit, None, w, cx)
            })
        });
        check(cx, preedit);
    }
    reset();
    cx.update(|w, cx| reader.update(cx, |r, cx| r.replace_text_in_range(None, "水电费", w, cx)));
    check(cx, "水电费");
    reset();
    cx.simulate_input("1");
    check(cx, "水电费1");
    reset();
    cx.simulate_keystrokes("backspace");
    check(cx, "水电费");
    // Editing a chart still reveals just that chart. Moving out restores it.
    reset();
    cx.simulate_keystrokes("cmd-up down down down down down");
    cx.run_until_parked();
    reset();
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    assert!(!CODE_PANEL.take().is_empty());
    let text = cx.update(|_, cx| reader.read(cx).value());
    assert_eq!(
        DRAWN_FIGURES.take(),
        BTreeSet::from([text.find("```mermaid").unwrap(), text.find("$$").unwrap()])
    );
    reset();
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    reset();
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    check(cx, "水电费");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        raw.replace("|  |  |  |", "| 水电费 |  |  |")
    );
}

#[gpui::test]
fn alula_figures_stay_visible_while_reparsing_large_notes(cx: &mut TestAppContext) {
    use live_markdown::VISIBLE_FENCES;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    DRAWN_FIGURES.take();
    let raw = format!("前言\n\n{CHARTS}\n\n后记\n\n{}", "其他内容\n".repeat(2700));
    assert!(raw.len() > 32768);
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.clone())));
    cx.simulate_keystrokes("cmd-v cmd-up");
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    assert!(
        DRAWN_FIGURES
            .take()
            .contains(&raw.find("```vega-lite").unwrap())
    );
    for (keys, prefix) in [
        ("x", "x"),
        ("backspace", ""),
        ("cmd-z", "x"),
        ("shift-cmd-z", ""),
    ] {
        VISIBLE_FENCES.take();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        assert_eq!(
            VISIBLE_FENCES.take(),
            Vec::<usize>::new(),
            "{keys} 时图表短暂退回源码"
        );
        let expected = raw.find("```vega-lite").unwrap() + prefix.len();
        assert!(DRAWN_FIGURES.take().contains(&expected));
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).value().as_str(),
                format!("{prefix}{raw}")
            )
        });
    }
}

// Use the actual image quad and its clip, not the nominal Markdown block size.
fn chart_bounds(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> gpui::Bounds<gpui::Pixels> {
    use live_markdown::figures::FIGURE_BOUNDS;
    cx.run_until_parked();
    FIGURE_BOUNDS.take();
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    let paints = FIGURE_BOUNDS.take();
    let &(bounds, clip) = paints.last().expect("chart was not painted");
    assert!(
        bounds.size.width > px(250.) && bounds.size.height > px(120.),
        "{bounds:?} {clip:?}"
    );
    assert!(
        paints
            .iter()
            .all(|&(rect, mask)| rect == bounds && mask == clip),
        "chart split into slices: {paints:?}"
    );
    let viewport = cx.debug_bounds("markdown-live").unwrap();
    let visible = bounds.intersect(&viewport);
    assert!(
        clip.top() <= visible.top()
            && clip.bottom() >= visible.bottom()
            && clip.left() <= visible.left()
            && clip.right() >= visible.right(),
        "clip {clip:?} cuts through {visible:?}"
    );
    bounds
}

#[gpui::test]
fn alula_chart_size_follows_column_and_clicks(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    let vega = CHARTS.split("\n\n").next().unwrap();
    let raw = format!("水电费\n\n{vega}\n\n水电费\n地方\n地方");
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.clone())));
    cx.simulate_keystrokes("cmd-v cmd-up");
    let chart = chart_bounds(&view, cx);
    let area = cx.debug_bounds("markdown-live").unwrap();
    assert!((chart.size.width - px(640.)).abs() < px(2.), "{chart:?}");
    assert!((chart.size.height - px(316.)).abs() < px(2.), "{chart:?}");
    assert!(chart.top() > area.top() + px(48.) && chart.bottom() < area.bottom());
    cx.simulate_resize(size(px(800.), px(800.)));
    let compact = chart_bounds(&view, cx);
    let narrow = cx.debug_bounds("markdown-live").unwrap();
    assert!(compact.size.width < chart.size.width && compact.size.width <= narrow.size.width);
    assert!((compact.size.width / compact.size.height - 680. / 336.).abs() < 0.01);
    cx.simulate_resize(size(px(1400.), px(900.)));
    let restored = chart_bounds(&view, cx);
    assert_eq!(restored, chart);
    cx.simulate_click(
        point(chart.center().x, chart.bottom() - px(12.)),
        Modifiers::default(),
    );
    cx.run_until_parked();
    let preview = cx.debug_bounds("markdown-vega-lite").unwrap();
    assert!(preview.size.height > px(250.), "{preview:?}");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 3));
    cx.simulate_resize(size(px(1024.), px(580.)));
    cx.run_until_parked();
    let panel = cx.debug_bounds("markdown-vega-lite").unwrap();
    let short = cx.debug_bounds("markdown-live").unwrap();
    assert!(
        panel.size.height < short.size.height * 0.5,
        "{panel:?} {short:?}"
    );
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-down");
    assert_eq!(chart_bounds(&view, cx), chart);
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    assert_eq!(chart_bounds(&view, cx), chart);
    cx.simulate_click(
        point(area.left() + px(2.), chart.bottom() + px(47.)),
        Modifiers::default(),
    );
    cx.simulate_input("新");
    let saved = raw.replace("\n\n水电费", "\n\n新水电费");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), saved));
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        saved
    );
}

#[gpui::test]
fn alula_chart_size_survives_scroll_and_pretty_json(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let compact = CHARTS.split("\n\n").next().unwrap();
    let json = compact.lines().nth(1).unwrap();
    let pretty =
        serde_json::to_string_pretty(&serde_json::from_str::<serde_json::Value>(json).unwrap())
            .unwrap();
    let long = compact.replace(json, &pretty);
    let raw = format!("前文\n\n{long}\n\n{}", "后文\n".repeat(50));
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw)));
    cx.simulate_keystrokes("cmd-v cmd-up");
    let first = chart_bounds(&view, cx);
    assert!((first.size.width - px(640.)).abs() < px(2.));
    let area = cx.debug_bounds("markdown-live").unwrap();
    let scroll = |cx: &mut gpui::VisualTestContext, amount| {
        cx.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(amount))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
    };
    scroll(cx, -160.);
    let clipped = chart_bounds(&view, cx);
    assert_eq!(first.size, clipped.size);
    assert!(clipped.top() < area.top() && clipped.bottom() > area.top());
    scroll(cx, 160.);
    assert_eq!(chart_bounds(&view, cx), first);
    cx.simulate_click(
        point(area.left() + px(4.), first.bottom() + px(47.)),
        Modifiers::default(),
    );
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor_position().line,
            long.lines().count() as u32 + 3
        )
    });
}

#[gpui::test]
fn alula_prose_parity_and_checkboxes(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let path = repo.path().join("notes.md");
    let src = "# **第一章**\n\n- [ ] 复核\n- [x] 提交\n\n9. **复核 *标题***\n10. 通过\n\n尾段";
    std::fs::write(&path, src).unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.markdown_numbered = true;
            s.settings.markdown_wide = true;
            s.settings.markdown_leading = 135;
        })
    });
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    live_markdown::FRAME.with_borrow(|f| {
        assert!(f.ordered.iter().any(|line| line.starts_with("9.")));
        assert!(f.ordered.iter().any(|line| line.starts_with("10.")));
    });
    let preview = cx.debug_bounds("markdown-column").unwrap();
    let heading = live_markdown::HEADING.get().unwrap().0;
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    let live = cx.debug_bounds("markdown-live").unwrap();
    assert_eq!(live.size.width, preview.size.width);
    assert_eq!(live_markdown::HEADING.get().unwrap().0, heading);
    let toggle = point(live.left() + px(8.), live.top() + px(55.));
    cx.simulate_click(toggle, Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            src.replacen("[ ]", "[x]", 1)
        )
    });
    cx.simulate_click(toggle, Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), src));
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        src.replacen("[ ]", "[x]", 1)
    );
    click(cx, "source-lock");
    assert_eq!(
        cx.debug_bounds("markdown-column").unwrap().size.width,
        live.size.width
    );
}

#[gpui::test]
fn alula_embed_relative_images_edit_and_read(cx: &mut TestAppContext) {
    use live_markdown::{figures::FIGURE_BOUNDS, inline::DRAWN_INLINE};
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    std::fs::create_dir(repo.path().join("docs")).unwrap();
    let path = repo.path().join("docs/example.md");
    image::RgbaImage::from_pixel(120, 60, image::Rgba([20, 90, 240, 255]))
        .save(repo.path().join("图 片.png"))
        .unwrap();
    let body = "# 示例\n\n![示例][图]\n\n标签 <img alt='小图' src='../图 片.png'> 完成\n\n<p align='center'><img width='80' src='../图%20片.png'></p>\n\n结束\n\n[图]: ../图%20片.png";
    std::fs::write(&path, body).unwrap();
    cx.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, cx, |s| s.rendered.is_some() && !s.busy);
    let redraw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
    };
    redraw(cx);
    let preview = picture(0).unwrap();
    assert_eq!(preview.size, size(px(120.), px(60.)));
    assert!(live_markdown::inline::DRAWN_INLINE.get().is_some());
    assert_eq!(picture(2).unwrap().size, size(px(80.), px(40.)));
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-up");
    FIGURE_BOUNDS.take();
    DRAWN_INLINE.take();
    redraw(cx);
    let painted = FIGURE_BOUNDS.take();
    let (first, _) = painted
        .iter()
        .find(|(b, _)| b.size == preview.size)
        .unwrap();
    assert!(
        painted
            .iter()
            .any(|(b, _)| b.size == size(px(80.), px(40.)))
    );
    assert_eq!(DRAWN_INLINE.take(), body.find("<img"));
    assert!(
        (first.center().y - preview.center().y).abs() < px(15.),
        "{first:?}, {preview:?}"
    );
    cx.simulate_click(first.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("image-url").is_none());
    click(cx, "image-edit");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(view.read(cx).tools.image_prompt.is_some());
        assert_eq!(view.read(cx).reader.read(cx).cursor(), 0);
    });
    assert!(cx.debug_bounds("image-url").is_some());
    cx.simulate_keystrokes("escape cmd-down");
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    redraw(cx);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), body));
    assert_eq!(std::fs::read_to_string(path).unwrap(), body);
}

#[gpui::test]
fn alula_embed_rebinds_identical_documents_and_missing_image(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    for (folder, width) in [("a", 96), ("b", 150), ("c", 0)] {
        let dir = repo.path().join(folder);
        std::fs::create_dir(&dir).unwrap();
        if width > 0 {
            image::RgbaImage::from_pixel(width, 48, image::Rgba([10, 100, 200, 255]))
                .save(dir.join("same.png"))
                .unwrap();
        }
        std::fs::write(dir.join("test.md"), "![示意图](same.png)\n\n正文").unwrap();
    }
    for (folder, width) in [("a", 96), ("b", 150), ("c", 0), ("a", 96)] {
        let relative = std::path::PathBuf::from(folder).join("test.md");
        let path = repo.path().join(&relative);
        cx.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
        poll_until(&view, cx, |s| {
            !s.busy && s.selected.as_ref() == Some(&relative) && s.rendered.is_some()
        });
        cx.run_until_parked();
        // GPUI recycles selector bounds across frames. Observe only fresh resolutions.
        live_markdown::figures::PREVIEW_IMAGE.take();
        cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
        assert_eq!(
            live_markdown::figures::PREVIEW_IMAGE.take(),
            Some((width != 0).then_some(width)),
            "{folder}"
        );
        if width == 0 {
            assert!(live_markdown::figures::IMAGE_ERRORS.with_borrow(|v| !v.is_empty()))
        } else {
            assert_eq!(picture(0).unwrap().size.width, px(width as f32))
        }
    }
}

#[gpui::test]
fn alula_embed_break_click_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let path = repo.path().join("breaks.md");
    let raw = "第一行<br>第二行 &amp; 说明\n\n末尾";
    std::fs::write(&path, raw).unwrap();
    cx.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, cx, |s| s.rendered.is_some() && !s.busy);
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(area.origin + point(px(18.), px(36.)), Modifiers::default());
    cx.run_until_parked();
    let pos = cx.update(|_, cx| view.read(cx).reader.read(cx).cursor());
    assert!(
        (raw.find("第二行").unwrap()..raw.find(" &").unwrap()).contains(&pos),
        "{pos}"
    );
    cx.simulate_input("补");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            format!("{}补{}", &raw[..pos], &raw[pos..])
        )
    });
    cx.simulate_keystrokes("cmd-z");
    click(cx, "source-lock");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
}

#[gpui::test]
fn alula_insert_image_shortcut_menu_preview_undo(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("note.md");
    let pic = repo.path().join("图 片(1).png");
    image::RgbaImage::from_pixel(90, 45, image::Rgba([100, 20, 10, 255]))
        .save(&pic)
        .unwrap();
    let raw = "  完成\n\n";
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| {
        s.content_loaded && s.rendered.is_some() && !s.busy
    });
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    for (index, guides) in [false, true, false].into_iter().enumerate() {
        if index > 0 {
            click(win, "markdown-toggle");
        }
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).shows_indent_guides(), guides));
    }
    let pick = |win: &mut gpui::VisualTestContext, choice: Option<std::path::PathBuf>| {
        win.update(|_, cx| view.update(cx, |s, _| s.image_choice = Some(choice)))
    };
    pick(win, Some(pic.clone()));
    live_markdown::figures::FIGURE_BOUNDS.take();
    win.simulate_keystrokes("cmd-shift-i");
    win.run_until_parked();
    click(win, "image-file");
    poll_until(&view, win, |s| s.tools.modified);
    win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    win.run_until_parked();
    assert!(
        live_markdown::figures::FIGURE_BOUNDS
            .take()
            .iter()
            .any(|(b, _)| b.size == size(px(90.), px(45.)))
    );
    let text = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(
        text.contains("![图 片(1)](") && text.contains("%20") && !text.contains("/var/"),
        "{text}"
    );
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
    pick(win, None);
    click(win, "block-handle");
    win.run_until_parked();
    // GPUI keeps old selectors. Check the first opening before expanding 转换为.
    assert!(win.debug_bounds("block-new").is_some());
    assert!(
        win.debug_bounds("block-image").is_none(),
        "图片重复出现在一级菜单"
    );
    win.simulate_keystrokes("down down right");
    win.run_until_parked();
    let table = win.debug_bounds("表格").unwrap();
    let image = win.debug_bounds("block-image").unwrap();
    let quote = win.debug_bounds("引用块").unwrap();
    for id in [
        "block-key-表格",
        "block-key-block-image",
        "block-key-引用块",
        "block-key-一级标题",
        "block-key-Mermaid 图表",
    ] {
        let hint = win
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        assert!(
            hint.left() > table.left() + px(70.) && hint.right() <= table.right() + px(1.),
            "{id} {hint:?} {table:?}"
        );
    }
    assert_eq!(image.left(), table.left());
    assert!(table.bottom() <= image.top() && image.bottom() <= quote.top());
    let caret = win.debug_bounds("block-handle").unwrap().center();
    let x = win.debug_bounds("markdown-live").unwrap().left();
    click(win, "block-image");
    win.run_until_parked();
    let panel = win.debug_bounds("image-panel").unwrap();
    assert!(
        (panel.left() - x).abs() < px(6.) && (panel.top() - caret.y - px(20.)).abs() < px(6.),
        "{caret:?} -> {panel:?}"
    );
    click(win, "image-file");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.image_choice.is_none());
        assert_eq!(s.reader.read(cx).value().as_str(), raw);
    });
    pick(win, Some(pic));
    click(win, "block-handle");
    win.simulate_keystrokes("down down right down down enter");
    win.run_until_parked();
    click(win, "image-file");
    poll_until(&view, win, |s| s.tools.modified);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.tools.modified && !s.busy);
    click(win, "source-lock");
    win.run_until_parked();
    assert_eq!(picture(0).unwrap().size, size(px(90.), px(45.)));
    assert_eq!(std::fs::read_to_string(path).unwrap(), text.as_str());
}

#[gpui::test]
fn alula_insert_image_external_on_own_line(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let other = tempfile::tempdir().unwrap();
    let pic = other.path().join("logo.png");
    image::RgbaImage::from_pixel(48, 20, image::Rgba([10, 30, 100, 255]))
        .save(&pic)
        .unwrap();
    let existing = repo.path().join("logo.png");
    std::fs::write(&existing, "保留").unwrap();
    click(win, "new-file");
    win.run_until_parked();
    win.simulate_input("插图位置");
    win.simulate_keystrokes("shift-left shift-left");
    win.update(|_, cx| view.update(cx, |s, _| s.image_choice = Some(Some(pic.clone()))));
    assert!(
        win.debug_bounds("markdown-image-insert").is_none(),
        "底栏不应有插图入口"
    );
    win.simulate_keystrokes("cmd-shift-i");
    win.run_until_parked();
    click(win, "image-file");
    poll_until(&view, win, |s| {
        s.files.iter().any(|p| p.ends_with("logo-2.png"))
    });
    win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            "插图\n![位置](logo-2.png)\n"
        )
    });
    let original = picture(0).unwrap();
    win.simulate_click(original.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-right");
    let right = live_markdown::IMAGE_HIT.get().unwrap();
    assert!(
        right.left() > original.left() + px(100.),
        "{original:?} {right:?}"
    );
    click(win, "image-center");
    let center = live_markdown::IMAGE_HIT.get().unwrap();
    assert_eq!(center, original);
    win.simulate_keystrokes("escape cmd-z cmd-z");
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            "插图\n![位置](logo-2.png)\n"
        )
    });
    assert_eq!(std::fs::read_to_string(existing).unwrap(), "保留");
    let imported = repo.path().join("logo-2.png");
    assert_eq!(
        std::fs::read(&imported).unwrap(),
        std::fs::read(pic).unwrap()
    );
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "插图位置"));
    assert!(imported.exists());
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain", "--", "logo-2.png"])
        .current_dir(repo.path())
        .output()
        .unwrap();
    assert_eq!(status.stdout, b"?? logo-2.png\n");
}

#[gpui::test]
fn alula_embed_https_preview_and_preference(cx: &mut TestAppContext) {
    use live_markdown::{
        figures::{FIGURE_BOUNDS, PREVIEW_IMAGE},
        inline::DRAWN_INLINE,
    };
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("note.md");
    let body = "![示例](https://images.example.test/redirect.jpg?q=1)\n\n文中 <img src='https://images.example.test/redirect.jpg?q=1'>\n\n尾段";
    std::fs::write(&path, body).unwrap();
    PREVIEW_IMAGE.take();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| {
        s.rendered.is_some() && !s.busy && PREVIEW_IMAGE.get().is_some()
    });
    assert_eq!(PREVIEW_IMAGE.get(), Some(Some(132)));
    assert_eq!(picture(0).unwrap().size, size(px(132.), px(66.)));
    assert!(live_markdown::inline::DRAWN_INLINE.get().is_some());
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up right");
    win.run_until_parked();
    let editor = win.debug_bounds("markdown-live").unwrap();
    let preview = live_markdown::figures::ACTIVE_IMAGE
        .take()
        .expect("active bitmap");
    assert!(
        preview.top() > editor.top() && preview.top() < editor.top() + px(55.),
        "{preview:?} {editor:?}"
    );
    FIGURE_BOUNDS.take();
    DRAWN_INLINE.take();
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    assert!(
        FIGURE_BOUNDS
            .take()
            .iter()
            .any(|(b, _)| b.size == size(px(132.), px(66.)))
    );
    assert_eq!(DRAWN_INLINE.get(), body.find("<img"));
    for enabled in [false, true] {
        win.simulate_keystrokes("cmd-,");
        click(win, "settings-markdown");
        click(win, "markdown-remote-images");
        win.simulate_keystrokes("escape");
        win.run_until_parked();
        DRAWN_INLINE.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        assert_eq!(DRAWN_INLINE.get().is_some(), enabled);
    }
    click(win, "source-lock");
    win.run_until_parked();
    assert_eq!(std::fs::read_to_string(path).unwrap(), body);
}

#[gpui::test]
fn alula_embed_https_edit_first(cx: &mut TestAppContext) {
    let painted = check_https_preview(cx, "https://images.example.test/photo.jpg");
    assert_eq!(painted, size(px(132.), px(66.)));
}

#[gpui::test]
#[ignore = "requires ALULA_TEST_IMAGE_URL and network access"]
fn alula_embed_https_live_transport(cx: &mut TestAppContext) {
    let url = std::env::var("ALULA_TEST_IMAGE_URL").expect("provide a public HTTPS image URL");
    let painted = check_https_preview(cx, &url);
    eprintln!("Image layout in editor and reader: {painted:?}");
}

fn check_https_preview(cx: &mut TestAppContext, url: &str) -> gpui::Size<gpui::Pixels> {
    use live_markdown::figures::FIGURE_BOUNDS;
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    click(win, "new-file");
    win.run_until_parked();
    live_markdown::figures::IMAGE_ERRORS.take();
    live_markdown::figures::ACTIVE_IMAGE.take();
    let raw = format!("![示例]({url})");
    win.simulate_input(&raw);
    win.simulate_keystrokes("enter");
    FIGURE_BOUNDS.take();
    win.simulate_keystrokes("cmd-up right");
    win.run_until_parked();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while live_markdown::figures::ACTIVE_IMAGE.get().is_none() {
        assert!(
            std::time::Instant::now() < deadline
                && live_markdown::figures::IMAGE_ERRORS.with_borrow(|v| v.is_empty()),
            "编辑中的网络图片未显示"
        );
        std::thread::sleep(std::time::Duration::from_millis(6));
        win.run_until_parked();
    }
    let area = win.debug_bounds("markdown-live").unwrap();
    let attached = live_markdown::figures::ACTIVE_IMAGE.get().unwrap();
    assert!(
        attached.top() > area.top() && attached.top() < area.top() + px(55.),
        "{attached:?}, {area:?}"
    );
    let caret = win.update(|_, cx| view.read(cx).reader.read(cx).cursor());
    win.simulate_click(attached.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-edit");
    win.update(|_, cx| {
        assert_eq!(view.read(cx).reader.read(cx).cursor(), caret);
        assert!(view.read(cx).tools.image_prompt.is_some());
    });
    win.simulate_keystrokes("escape cmd-down");
    win.run_until_parked();
    let painted = FIGURE_BOUNDS
        .take()
        .last()
        .expect("image drawn in text")
        .0
        .size;
    assert!(painted.width > px(0.) && painted.height > px(0.));
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.tools.modified && !s.busy);
    click(win, "source-lock");
    win.run_until_parked();
    assert_eq!(painted, attached.size);
    let read = picture(0).unwrap().size;
    assert!(
        (read.width - painted.width).abs() <= px(1.)
            && (read.height - painted.height).abs() <= px(1.),
        "{read:?} {painted:?}"
    );
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            format!("{raw}\n")
        )
    });
    painted
}

#[gpui::test]
fn alula_image_paste_clipboard_and_undo(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    click(win, "new-file");
    win.run_until_parked();
    let mut bytes = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(112, 56, image::Rgba([20, 60, 130, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes.into_inner());
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image)));
    win.simulate_keystrokes("cmd-v");
    win.run_until_parked();
    let raw = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(raw.starts_with("!["), "{raw}");
    let file = raw.split_once("](").unwrap().1.split(')').next().unwrap();
    assert_eq!(std::fs::read(repo.path().join(file)).unwrap(), image.bytes);
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().is_empty()));
    click(win, "markdown-toggle");
    win.simulate_keystrokes("cmd-v");
    win.run_until_parked();
    let next = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(next.contains("-2.png"), "{next}");
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("原文".into())));
    win.simulate_keystrokes("cmd-v");
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().ends_with("原文")));
}

#[gpui::test]
fn alula_image_insert_between_list_text_and_continue(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let file = repo.path().join("sample.png");
    image::RgbaImage::from_pixel(320, 120, image::Rgba([12, 20, 90, 255]))
        .save(&file)
        .unwrap();
    click(win, "new-file");
    let initial = "1. 上文\n2. 插图说明";
    win.simulate_input(initial);
    let text = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).value())
    };
    for (action, markup) in [("paste", "![image](image.png)"), ("url", "![](sample.png)")] {
        win.simulate_keystrokes("cmd-down left left");
        if action == "paste" {
            let image =
                gpui::Image::from_bytes(gpui::ImageFormat::Png, std::fs::read(&file).unwrap());
            win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image)));
            win.simulate_keystrokes("cmd-v");
        } else {
            win.simulate_keystrokes("cmd-shift-i");
            win.run_until_parked();
            win.simulate_input("sample.png");
            win.simulate_keystrokes("enter");
        }
        win.run_until_parked();
        assert_eq!(
            text(win).as_str(),
            format!("1. 上文\n2. 插图\n   {markup}\n   说明")
        );
        win.simulate_input(&"图后正常换行".repeat(18));
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        let image = picture(0).unwrap();
        assert_eq!(image.size, size(px(320.), px(120.)));
        let caret = win.update(|_, cx| view.read(cx).reader.read(cx).caret_bounds().unwrap());
        assert!(
            caret.top() > image.bottom() + px(20.),
            "{image:?} {caret:?}"
        );
        assert!(text(win).ends_with("图后正常换行说明"));
        win.simulate_keystrokes("cmd-z cmd-z");
        assert_eq!(text(win).as_str(), initial);
    }
}

#[gpui::test]
fn alula_image_reuses_existing_line_boundaries(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::from_pixel(160, 80, image::Rgba([10, 20, 30, 255]))
        .save(repo.path().join("p.png"))
        .unwrap();
    click(win, "new-file");
    for (raw, keys, expected) in [
        ("标题\n尾段", "cmd-up cmd-right", "标题\n![](p.png)\n尾段"),
        ("标题\n\n尾段", "cmd-up down", "标题\n![](p.png)\n尾段"),
        ("1. 清单\n2. ", "cmd-down", "1. 清单\n2. ![](p.png)\n   "),
        (
            "1. 清单\n2. 说明",
            "cmd-down left left",
            "1. 清单\n2. ![](p.png)\n   说明",
        ),
        (
            "| 项 | 值 |\n| --- | --- |\n| A | 备注 |",
            "cmd-down left left left left",
            "| 项 | 值 |\n| --- | --- |\n| A | ![](p.png)<br>备注 |",
        ),
    ] {
        win.simulate_keystrokes("cmd-a");
        win.simulate_input(raw);
        win.run_until_parked();
        win.simulate_keystrokes(keys);
        win.simulate_keystrokes("cmd-shift-i");
        win.run_until_parked();
        win.simulate_input("p.png");
        win.simulate_keystrokes("enter");
        win.run_until_parked();
        if raw.starts_with("1. ") {
            win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
            win.run_until_parked();
            assert_eq!(picture(0).unwrap().size, size(px(160.), px(80.)));
        }
        win.update(|_, cx| {
            let reader = view.read(cx).reader.read(cx);
            assert_eq!(reader.value().as_str(), expected);
            let next = expected.split_once("![](p.png)").unwrap().1;
            let continuation = next
                .trim_start_matches(['\n', ' '])
                .trim_start_matches("<br>");
            assert_eq!(reader.cursor(), expected.len() - continuation.len());
        });
        win.simulate_keystrokes("cmd-z");
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
    }
}

#[gpui::test]
fn alula_image_old_inline_text_wraps_without_rewriting(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::from_pixel(200, 80, image::Rgba([120, 60, 10, 255]))
        .save(repo.path().join("example.png"))
        .unwrap();
    let raw = format!(
        "1. 上文\n2. ![图](example.png){}",
        "图片后很长的一段说明文字".repeat(20)
    );
    let path = repo.path().join("inline.md");
    std::fs::write(&path, &raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    for width in [1400., 930., 1400.] {
        win.simulate_resize(size(px(width), px(900.)));
        win.run_until_parked();
        let image = picture(0).unwrap();
        let caret = win.update(|_, cx| view.read(cx).reader.read(cx).caret_bounds().unwrap());
        let body = win.debug_bounds("markdown-live").unwrap();
        assert!(image.size.height > px(18.), "{image:?}");
        assert!(
            caret.top() > image.bottom() + px(20.) && body.contains(&caret.center()),
            "{caret:?} {image:?}"
        );
    }
    win.simulate_input("。");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            format!("{raw}。")
        )
    });
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
    assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
}

#[gpui::test]
fn alula_image_search_preview_restores_results(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let file = repo.path().join("search.png");
    image::RgbaImage::from_pixel(240, 90, image::Rgba([10, 20, 120, 255]))
        .save(&file)
        .unwrap();
    std::fs::write(repo.path().join("picture.md"), "![示例](search.png)").unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 4);
    click(win, "search-project");
    win.simulate_input("picture.md");
    win.run_until_parked();
    win.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    poll_until(&view, win, |s| s.lookup.markdown.is_some());
    win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    win.run_until_parked();
    let position = win.debug_bounds("markdown-image-0").unwrap().center();
    win.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    win.simulate_mouse_up(position, gpui::MouseButton::Left, Modifiers::default());
    win.run_until_parked();
    assert!(win.debug_bounds("image-preview-bitmap").is_some());
    win.simulate_keystrokes("cmd-c escape");
    assert_clipboard_image(win, &std::fs::read(file).unwrap());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Search));
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::None && s.rendered.is_some()
    });
}

#[gpui::test]
fn alula_image_double_click_read_edit_copy_and_close(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let file = repo.path().join("wide.png");
    image::RgbaImage::from_pixel(2100, 420, image::Rgba([12, 20, 90, 255]))
        .save(&file)
        .unwrap();
    let bytes = std::fs::read(file).unwrap();
    let raw = "标题\n\n<img width='168' src='wide.png'>\n\n文中 ![示例](wide.png) 尾段";
    let path = repo.path().join("note.md");
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    for edit in [false, true] {
        if edit {
            click(win, "source-lock");
            win.simulate_keystrokes("cmd-up");
        } else {
            win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
            win.run_until_parked();
            win.simulate_click(picture(0).unwrap().center(), Modifiers::default());
            win.simulate_keystrokes("cmd-c");
            assert_clipboard_image(win, &bytes);
        }
        for (index, close) in [(0, "key"), (1, "button"), (0, "outside")] {
            win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
            win.run_until_parked();
            let original = picture(index).unwrap();
            let position = original.center();
            win.simulate_click(position, Modifiers::default());
            win.simulate_event(gpui::MouseDownEvent {
                button: Left,
                position,
                click_count: 2,
                ..Default::default()
            });
            win.simulate_mouse_up(position, Left, Modifiers::default());
            win.run_until_parked();
            let large = win
                .debug_bounds("image-preview-bitmap")
                .expect("full preview");
            assert!(large.size.width > original.size.width * 2.);
            assert!((large.size.width / large.size.height - 5.).abs() < 0.1);
            if close == "key" {
                win.simulate_keystrokes("cmd-c");
                assert_clipboard_image(win, &bytes);
                win.simulate_keystrokes("escape");
            } else if close == "button" {
                click(win, "image-preview-copy");
                assert_clipboard_image(win, &bytes);
                click(win, "image-preview-close");
            } else {
                win.simulate_click(point(px(30.), px(200.)), Modifiers::default());
            }
            win.run_until_parked();
            win.update(|w, cx| {
                view.update(cx, |s, cx| {
                    assert!(s.image_panel(w, cx).is_none());
                    assert!(!s.tools.modified);
                    assert_eq!(s.reader.read(cx).value().as_str(), raw);
                })
            });
            assert_eq!(picture(index), Some(original));
        }
    }
    win.simulate_input("甲");
    win.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().starts_with('甲')));
    assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
}

#[gpui::test]
fn alula_image_tree_drop_at_pointer(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("z.png");
    image::RgbaImage::from_pixel(80, 40, image::Rgba([70, 90, 240, 255]))
        .save(&path)
        .unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "new-file");
    win.simulate_input("前段\n\n后文");
    win.run_until_parked();
    let a = win.debug_bounds("file-2").unwrap().center();
    let b = win.debug_bounds("markdown-live").unwrap().origin + point(px(4.), px(36.));
    let left = gpui::MouseButton::Left;
    win.simulate_mouse_down(a, left, Modifiers::default());
    win.simulate_mouse_move(a + point(px(12.), px(0.)), Some(left), Modifiers::default());
    win.simulate_mouse_move(b, Some(left), Modifiers::default());
    win.simulate_mouse_up(b, left, Modifiers::default());
    win.run_until_parked();
    let raw = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(
        raw.starts_with("前段\n![z](z.png)") && raw.ends_with("后文"),
        "{raw}"
    );
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            "前段\n\n后文"
        )
    });
}

#[gpui::test]
fn alula_image_failure_and_scrolling_link(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    use live_markdown::figures::{ACTIVE_IMAGE, IMAGE_ERRORS};
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::from_pixel(180, 90, image::Rgba([20, 120, 40, 255]))
        .save(repo.path().join("ok.png"))
        .unwrap();
    let path = repo.path().join("doc.md");
    let raw = format!(
        "前文\n\n![{}](ok.png)\n\n后文\n\n![缺图](missing.png)\n\n图标 ![标记](missing.png) 继续\n\n{}",
        "两行文字".repeat(22),
        "滚动正文\n\n".repeat(35)
    );
    std::fs::write(&path, &raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    win.run_until_parked();
    assert!(live_markdown::figures::IMAGE_ERRORS.with_borrow(|v| !v.is_empty()));
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-up");
    live_markdown::figures::FIGURE_BOUNDS.take();
    let paint = |win: &mut gpui::VisualTestContext| {
        ACTIVE_IMAGE.take();
        IMAGE_ERRORS.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
    };
    paint(win);
    let target = live_markdown::figures::FIGURE_BOUNDS
        .take()
        .last()
        .unwrap()
        .0;
    win.simulate_click(target.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-edit");
    win.run_until_parked();
    assert!(win.debug_bounds("image-url").is_some());
    win.simulate_keystrokes("escape cmd-up cmd-right right right right");
    win.run_until_parked();
    paint(win);
    let original = ACTIVE_IMAGE.get().unwrap();
    let area = win.debug_bounds("markdown-live").unwrap();
    assert!(original.top() >= area.top() + px(96.), "{original:?}");
    let failures = IMAGE_ERRORS.take();
    let block = failures.iter().find(|(_, inline)| !*inline).unwrap().0;
    assert!(block.top() > original.bottom() + px(30.));
    assert!(
        failures
            .iter()
            .any(|(b, inline)| *inline && b.top() > block.bottom())
    );
    let scroll = |win: &mut gpui::VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        paint(win);
    };
    let corner = original.bottom_right();
    win.simulate_mouse_down(corner, MouseButton::Left, Modifiers::default());
    for dx in [20., 80., 42.] {
        ACTIVE_IMAGE.take();
        IMAGE_ERRORS.take();
        win.simulate_mouse_move(
            corner + point(px(dx), px(dx / 2.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        win.run_until_parked();
        assert_eq!(
            ACTIVE_IMAGE.get().unwrap().size.width,
            original.size.width + px(dx)
        );
        let below = IMAGE_ERRORS
            .take()
            .into_iter()
            .find(|(_, inline)| !*inline)
            .unwrap()
            .0;
        assert!((below.top() - block.top() - px(dx / 2.)).abs() <= px(1.));
    }
    win.simulate_keystrokes("escape");
    win.simulate_mouse_up(corner, MouseButton::Left, Modifiers::default());
    win.run_until_parked();
    assert_eq!(ACTIVE_IMAGE.get(), Some(original));
    win.simulate_click(original.center(), Modifiers::default());
    win.run_until_parked();
    let bar = win.debug_bounds("image-toolbar").unwrap();
    scroll(win, -60.);
    assert!(win.debug_bounds("image-toolbar").unwrap().top() < bar.top() - px(20.));
    assert!(ACTIVE_IMAGE.get().unwrap().top() < original.top() - px(20.));
    scroll(win, 60.);
    let below = point(area.left() + px(3.), original.bottom() + px(45.));
    win.simulate_click(below, Modifiers::default());
    win.run_until_parked();
    // GPUI retains debug selectors from earlier frames. Check the current
    // toolbar and the actual caret after the same outside click.
    win.update(|w, cx| view.update(cx, |s, cx| assert!(s.image_toolbar(w, cx).is_none())));
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 4));
    paint(win);
    let missing = IMAGE_ERRORS
        .take()
        .into_iter()
        .find(|(_, inline)| !*inline)
        .unwrap()
        .0;
    win.simulate_click(missing.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-edit");
    paint(win);
    assert!(IMAGE_ERRORS.take().iter().any(|(_, inline)| !*inline));
    win.update(|_, cx| {
        let r = view.read(cx).reader.read(cx);
        assert!(view.read(cx).tools.image_prompt.is_some());
        assert_eq!(r.value().as_str(), raw);
    });
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("ok.png");
    win.simulate_keystrokes("enter");
    paint(win);
    assert!(IMAGE_ERRORS.take().iter().all(|(_, inline)| *inline));
    win.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .contains("![缺图](ok.png)")
        )
    });
}

#[gpui::test]
fn alula_scroll_mode_keeps_visible_block(cx: &mut TestAppContext) {
    use live_markdown::figures::FIGURE_BOUNDS;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::from_pixel(160, 80, image::Rgba([20, 120, 40, 255]))
        .save(repo.path().join("marker.png"))
        .unwrap();
    let path = repo.path().join("long.md");
    let intro = "## 小节\n\n第一行\n第二行\n\n|项目|日期|\n|---|---|\n|打印|今天|\n\n".repeat(14);
    let raw = format!(
        "{intro}{}![定位](marker.png)\n\n{}",
        "上文\n\n".repeat(14),
        "后文".repeat(5600)
    );
    std::fs::write(&path, &raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    let area = win.debug_bounds("markdown-column").unwrap();
    let scroll = |win: &mut gpui::VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), dy)),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    let image_y = |win: &mut gpui::VisualTestContext, editing| {
        poll_until(&view, win, |s| {
            s.tools.live_task.is_none() && s.tools.editing == editing
        });
        FIGURE_BOUNDS.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).tools.editing, editing));
        if editing {
            FIGURE_BOUNDS
                .take()
                .last()
                .expect("image visible in editor")
                .0
                .top()
        } else {
            picture(0).expect("image visible in reader").top()
        }
    };
    for _ in 0..32 {
        if let Some(b) = picture(0) {
            if (b.top() - area.center().y).abs() > px(25.) {
                scroll(win, area.center().y - b.top());
                continue;
            }
            break;
        }
        scroll(win, px(-240.));
    }
    let start = image_y(win, false);
    assert!((start - area.center().y).abs() < px(50.), "{start:?}");
    click(win, "source-lock");
    let live = image_y(win, true);
    assert!((start - live).abs() < px(26.), "{start:?} -> {live:?}");
    scroll(win, px(-155.));
    let after = image_y(win, true);
    assert!(after < live - px(100.));
    for _ in 0..3 {
        win.simulate_keystrokes("cmd-e");
        let read = image_y(win, false);
        assert!((read - after).abs() < px(26.), "{after:?} -> {read:?}");
        click(win, "source-lock");
        let back = image_y(win, true);
        assert!((back - after).abs() < px(5.), "{after:?} -> {back:?}");
    }
    win.simulate_click(
        point(area.left() + px(10.), after + px(135.)),
        Modifiers::default(),
    );
    win.simulate_keystrokes("x cmd-e");
    answer_dialog(win, "保存并锁定");
    poll_until(&view, win, |s| !s.tools.editing && !s.busy);
    let locked = image_y(win, false);
    assert!((locked - after).abs() < px(26.), "{after:?} -> {locked:?}");
    assert!(std::fs::read_to_string(path).unwrap().contains('x'));
}

#[gpui::test]
fn alula_image_properties_table_and_url(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    for name in ["a.png", "b.png"] {
        image::RgbaImage::from_pixel(180, 90, image::Rgba([120, 60, 10, 255]))
            .save(repo.path().join(name))
            .unwrap();
    }
    let path = repo.path().join("grid.md");
    let raw = "# 账单\n\n| 水电费 | 项目 |\n| --- | --- |\n| ![票据](a.png) | 原文 |\n| 次行 | 保留 |\n\n末尾\n";
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    click(win, "source-lock");
    let photo = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::IMAGE_HIT.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        live_markdown::IMAGE_HIT.take().unwrap()
    };
    let text = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).value())
    };
    let before = photo(win);
    win.simulate_click(before.center(), Modifiers::default());
    win.run_until_parked();
    assert!(win.debug_bounds("image-url").is_none());
    click(win, "image-edit");
    win.run_until_parked();
    assert!(win.debug_bounds("image-url").is_some());
    assert_eq!(photo(win), before);
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("b.png");
    win.simulate_keystrokes("enter");
    assert!(text(win).contains("![票据](b.png)"));
    let b = photo(win);
    win.simulate_click(b.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-right");
    let right = photo(win);
    assert!(
        right.left() > b.right() && right.size == b.size,
        "{b:?} {right:?}"
    );
    click(win, "image-center");
    let center = photo(win);
    assert!(
        (center.left() - (b.left() + right.left()) * 0.5).abs() < px(2.),
        "{center:?}"
    );
    click(win, "image-left");
    assert_eq!(photo(win), b);
    win.simulate_keystrokes("escape cmd-z cmd-z cmd-z cmd-down");
    assert!(text(win).contains("![票据](b.png)"));
    assert_eq!(photo(win), b);
    let next_row = |win: &mut gpui::VisualTestContext, y| {
        win.update(|_, cx| {
            view.read(cx)
                .reader
                .read(cx)
                .index_for_mouse_position(point(b.left() + px(5.), y))
        })
    };
    let y = b.bottom() + px(18.);
    let next = next_row(win, y);
    assert!(next >= raw.find("次行").unwrap() - 2);
    for (corner, direction) in [
        (b.origin, point(px(-1.), px(-1.))),
        (b.top_right(), point(px(1.), px(-1.))),
        (b.bottom_left(), point(px(-1.), px(1.))),
        (b.bottom_right(), point(px(1.), px(1.))),
    ] {
        let to = corner + point(direction.x * 100., direction.y * 50.);
        win.simulate_mouse_down(corner, Left, Modifiers::default());
        win.simulate_mouse_move(to, Left, Modifiers::default());
        let during = photo(win);
        assert!(
            during.size.width >= b.size.width + px(96.),
            "{corner:?} {during:?}"
        );
        assert!(next_row(win, y) < next, "next row did not move");
        assert!(!text(win).contains("width="));
        win.simulate_mouse_move(corner, Left, Modifiers::default());
        assert_eq!(photo(win), b);
        assert_eq!(next_row(win, y), next);
        win.simulate_keystrokes("escape");
        win.simulate_mouse_up(to, Left, Modifiers::default());
        assert_eq!(photo(win), b);
    }
    let after = |win: &mut gpui::VisualTestContext| win.debug_bounds("block-handle").unwrap().top();
    let top = after(win);
    let corner = b.bottom_right() - point(px(2.), px(2.));
    let to = corner + point(px(80.), px(40.));
    win.simulate_mouse_down(corner, Left, Modifiers::default());
    for dx in [22., 32., 60., 44., 80.] {
        live_markdown::IMAGE_HIT.take();
        win.simulate_mouse_move(
            corner + point(px(dx), px(dx / 2.)),
            Left,
            Modifiers::default(),
        );
        win.run_until_parked();
        let now = live_markdown::IMAGE_HIT.get().unwrap();
        assert!((now.size.width - b.size.width - px(dx)).abs() < px(1.));
        assert!(
            (after(win) - top - (now.size.height - b.size.height)).abs() <= px(2.),
            "{b:?} {now:?} {top:?} {:?}",
            after(win)
        );
    }
    assert!(!text(win).contains("width="));
    win.simulate_mouse_up(to, Left, Modifiers::default());
    let resized = photo(win);
    win.simulate_click(resized.center(), Modifiers::default());
    win.simulate_keystrokes("cmd-c");
    assert_clipboard_image(win, &std::fs::read(repo.path().join("b.png")).unwrap());
    assert!(
        resized.size.width > b.size.width + px(60.),
        "{b:?} {resized:?}"
    );
    assert!((resized.size.width - resized.size.height * 2.).abs() < px(1.));
    let saved = text(win);
    assert!(
        saved.contains("width=")
            && saved.contains("b.png")
            && saved.contains("票据")
            && saved.contains("| 原文 |\n| 次行 | 保留 |")
    );
    win.simulate_keystrokes("cmd-z");
    assert_eq!(photo(win), b);
    win.simulate_keystrokes("cmd-shift-z");
    assert_eq!(photo(win), resized);
    win.simulate_click(resized.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-edit");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("http://example.test/a.jpg");
    win.simulate_keystrokes("enter");
    win.run_until_parked();
    assert!(win.debug_bounds("image-url-error").is_some());
    win.simulate_keystrokes("escape");
    assert_eq!(text(win), saved);
    win.simulate_keystrokes("cmd-e");
    answer_dialog(win, "保存并锁定");
    poll_until(&view, win, |s| !s.tools.editing && !s.busy);
    assert_eq!(std::fs::read_to_string(path).unwrap(), saved.as_str());
    let read = picture(0).unwrap();
    assert!(
        (read.size.width - resized.size.width).abs() < px(2.),
        "{read:?} {resized:?}"
    );
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down cmd-shift-i");
    win.run_until_parked();
    win.simulate_input("https://images.example.test/test.png?x=1&y=2");
    click(win, "image-apply");
    assert!(text(win).contains("![](https://images.example.test/test.png?x=1&y=2)"));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(text(win), saved);
}

#[gpui::test]
fn alula_image_resize_cancel_replace_reopen_and_end(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    for name in ["a.png", "b.png"] {
        image::RgbaImage::from_pixel(240, 120, image::Rgba([120, 60, 10, 255]))
            .save(repo.path().join(name))
            .unwrap();
    }
    let path = repo.path().join("note.md");
    let raw = format!(
        "{}![原图](a.png \"说明\")\n",
        "## 小节\n\n文字\n\n".repeat(70)
    );
    std::fs::write(&path, &raw).unwrap();
    let open = |win: &mut gpui::VisualTestContext| {
        win.update(|w, cx| {
            view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx))
        });
        poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    };
    open(win);
    let area = win.debug_bounds("markdown-column").unwrap();
    for _ in 0..32 {
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-460.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    }
    let last = picture(0).unwrap();
    assert!(last.bottom() > area.bottom() - px(40.));
    click(win, "source-lock");
    let photo = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::IMAGE_HIT.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        live_markdown::IMAGE_HIT
            .take()
            .expect("last image remains visible")
    };
    let b = photo(win);
    assert!(
        (b.bottom() - last.bottom()).abs() < px(48.),
        "{b:?} {last:?}"
    );
    let from = b.bottom_right() - point(px(2.), px(2.));
    let to = from - point(px(80.), px(40.));
    for cancel in [true, false] {
        win.simulate_mouse_move(from, None, Modifiers::default());
        win.simulate_mouse_down(from, Left, Modifiers::default());
        win.simulate_mouse_move(to, Left, Modifiers::default());
        if cancel {
            win.simulate_keystrokes("escape");
        }
        win.simulate_mouse_up(to, Left, Modifiers::default());
        if cancel {
            assert_eq!(photo(win), b);
            win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
        }
    }
    let smaller = photo(win);
    assert_eq!(smaller.size, size(px(160.), px(80.)));
    win.simulate_click(smaller.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-edit");
    win.run_until_parked();
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.image_choice = Some(Some(repo.path().join("b.png")))
        })
    });
    click(win, "image-file");
    for _ in 0..120 {
        win.run_until_parked();
        if win.update(|_, cx| view.read(cx).reader.read(cx).value().contains("b.png")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(photo(win).size, smaller.size);
    win.simulate_keystrokes("cmd-e");
    answer_dialog(win, "保存并锁定");
    poll_until(&view, win, |s| !s.tools.editing && !s.busy);
    let updated = std::fs::read_to_string(&path).unwrap();
    assert!(
        updated.contains("b.png")
            && updated.contains("说明")
            && updated.contains("原图")
            && updated.contains("width=\"160\"")
    );
    let after = picture(0).unwrap();
    assert!(
        (last.bottom() - after.bottom()).abs() < px(3.),
        "{last:?} {after:?} {smaller:?}"
    );
    click(win, "close-tab-0");
    win.run_until_parked();
    open(win);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    assert_eq!(photo(win).size, smaller.size);
}

fn assert_clipboard_image(win: &mut gpui::VisualTestContext, bytes: &[u8]) {
    win.run_until_parked();
    win.update(|_, cx| {
        let item = cx.read_from_clipboard().unwrap();
        assert_eq!(item.text(), None);
        let Some(gpui::ClipboardEntry::Image(image)) = item.into_entries().next() else {
            panic!("expected an image on the virtual clipboard");
        };
        assert_eq!(image.bytes, bytes);
    });
}

#[gpui::test]
fn alula_image_copy_paste_pixels(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::from_pixel(180, 90, image::Rgba([12, 20, 90, 255]))
        .save(repo.path().join("receipt.png"))
        .unwrap();
    let path = repo.path().join("copy.md");
    let bytes = std::fs::read(repo.path().join("receipt.png")).unwrap();
    let expr = r#"![水电费](receipt.png "六月")"#;
    let raw = format!("账单\n\n{expr}\n\n");
    std::fs::write(&path, &raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    click(win, "source-lock");
    let paint = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::figures::FIGURE_BOUNDS.take();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        live_markdown::figures::FIGURE_BOUNDS.take()
    };
    let image = paint(win).last().unwrap().0;
    win.simulate_click(image.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-edit");
    win.simulate_keystrokes("cmd-right shift-left cmd-c");
    win.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "g"));
    win.simulate_keystrokes("escape");
    for source in ["keyboard", "button", "panel", "action"] {
        win.simulate_click(image.center(), Modifiers::default());
        win.run_until_parked();
        match source {
            "keyboard" => win.simulate_keystrokes("cmd-c"),
            "button" => click(win, "image-copy"),
            "panel" => {
                click(win, "image-edit");
                win.simulate_keystrokes("cmd-c");
            }
            _ => win.dispatch_action(gpui_component::input::Copy),
        }
        assert_clipboard_image(win, &bytes);
        win.simulate_keystrokes("cmd-down cmd-v");
        assert!(
            paint(win)
                .iter()
                .any(|(b, _)| b.top() > image.bottom() && b.size == image.size)
        );
        let inserted = win.update(|_, cx| view.read(cx).reader.read(cx).value());
        let second = inserted.strip_prefix(&raw).unwrap();
        let file = second.split_once("](").unwrap().1.trim_end_matches(")\n");
        assert_eq!(std::fs::read(repo.path().join(file)).unwrap(), bytes);
        win.simulate_keystrokes("cmd-z");
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), raw));
    }
}

#[gpui::test]
fn alula_block_keyboard_formats(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    click(win, "new-file");
    win.run_until_parked();
    win.simulate_input("标题");
    for (key, expected) in [
        ("alt-cmd-1", "# 标题"),
        ("alt-cmd-2", "## 标题"),
        ("alt-cmd-3", "### 标题"),
        ("alt-cmd-4", "#### 标题"),
        ("alt-cmd-5", "##### 标题"),
        ("alt-cmd-6", "###### 标题"),
        ("alt-cmd-0", "标题"),
        ("alt-cmd-7", "1. 标题"),
        ("alt-cmd-8", "- 标题"),
        ("alt-cmd-9", "- [ ] 标题"),
        ("alt-cmd-r", "> 标题"),
    ] {
        win.simulate_keystrokes(key);
        win.run_until_parked();
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).value().as_str(),
                expected,
                "{key}"
            )
        });
    }
    for (key, expected) in [
        ("alt-cmd-c", ""),
        ("alt-shift-cmd-v", "vega-lite"),
        ("alt-shift-cmd-f", "flowchart"),
        ("alt-shift-cmd-s", "mermaid"),
        ("alt-shift-cmd-p", "plantuml"),
        ("alt-shift-cmd-m", "mermaid"),
    ] {
        win.simulate_keystrokes(key);
        win.run_until_parked();
        win.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).value().as_str(),
                format!("```{expected}\n> 标题\n```"),
                "{key}"
            )
        });
        win.simulate_keystrokes("cmd-z");
        win.run_until_parked();
    }
    win.simulate_keystrokes("alt-cmd-0 alt-cmd-t");
    win.run_until_parked();
    let table = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(table.contains("---"));
    win.simulate_keystrokes("alt-cmd-3");
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value(), table));
}

#[gpui::test]
fn alula_image_toolbar_and_live_flow(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let file = repo.path().join("ticket.png");
    image::RgbaImage::from_pixel(180, 90, image::Rgba([12, 20, 90, 255]))
        .save(&file)
        .unwrap();
    let path = repo.path().join("pic.md");
    let raw = "票据\n\n![电费](ticket.png \"五月\")\n\n下方文字\n\n末段";
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    let text = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).value())
    };
    let image = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::IMAGE_HIT.get().unwrap()
    };
    let b = image(win);
    win.simulate_click(b.center(), Modifiers::default());
    win.run_until_parked();
    let bar = win
        .debug_bounds("image-toolbar")
        .expect("image toolbar above the picture");
    assert!(
        bar.bottom() <= b.top() && (bar.center().x - b.center().x).abs() < px(2.),
        "{bar:?} {b:?}"
    );
    assert!(win.debug_bounds("image-url").is_none());
    click(win, "image-left");
    let left = image(win);
    assert!(left.left() < b.left() - px(80.));
    click(win, "image-right");
    let right = image(win);
    assert!(right.left() > b.left() + px(80.));
    click(win, "image-center");
    assert_eq!(image(win), b);
    let aligned = text(win);
    win.simulate_keystrokes("escape cmd-down");
    win.run_until_parked();
    assert!(aligned.contains("五月") && aligned.contains("电费"));
    let start = b.bottom_right();
    let end = start + point(px(100.), px(50.));
    let caret = |win: &mut gpui::VisualTestContext| win.debug_bounds("block-handle").unwrap().top();
    let y = caret(win);
    win.simulate_mouse_down(start, Left, Modifiers::default());
    for dx in [10., 24., 50., 100., 40., 100.] {
        live_markdown::IMAGE_HIT.take();
        win.simulate_mouse_move(
            start + point(px(dx), px(dx / 2.)),
            Left,
            Modifiers::default(),
        );
        let during = image(win);
        assert!(
            (during.size.width - b.size.width - px(dx)).abs() < px(1.),
            "{during:?} {dx}"
        );
        assert!(
            (caret(win) - y - px(dx / 2.)).abs() <= px(1.),
            "{} -> {} dx={dx}",
            f32::from(y),
            f32::from(caret(win))
        );
        assert_eq!(text(win), aligned);
    }
    win.simulate_mouse_up(end, Left, Modifiers::default());
    let bigger = image(win);
    assert_eq!(bigger.size.width, px(280.));
    win.simulate_keystrokes("cmd-z");
    assert_eq!(text(win), aligned);
    let b = image(win);
    win.simulate_click(b.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-delete");
    assert_eq!(text(win).as_str(), "票据\n\n\n\n下方文字\n\n末段");
    assert!(file.exists());
    win.simulate_keystrokes("cmd-z");
    assert_eq!(text(win), aligned);
    let b = image(win);
    win.simulate_click(b.center(), Modifiers::default());
    win.run_until_parked();
    click(win, "image-right");
    let right = image(win);
    win.simulate_keystrokes("escape cmd-e");
    answer_dialog(win, "保存并锁定");
    poll_until(&view, win, |s| !s.tools.editing && !s.busy);
    let read = picture(0).unwrap();
    assert!(
        (right.right() - read.right()).abs() < px(12.),
        "{right:?} {read:?}"
    );
    click(win, "source-lock");
    assert_eq!(image(win), right);
}

#[gpui::test]
fn alula_image_table_caption_and_composition(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let name = "receipt-for-the-current-electricity-bill.png";
    image::RgbaImage::from_pixel(240, 120, image::Rgba([24, 63, 124, 255]))
        .save(repo.path().join(name))
        .unwrap();
    let path = repo.path().join("caption.md");
    let tag = format!(r#"<img width="180" src="{name}" alt="账单">"#);
    let raw = format!("| 项目 | 备注 |\n| --- | --- |\n| {tag} | 旁列 |\n| 次行 | 内容 |\n\n末尾");
    std::fs::write(&path, &raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    let reader = win.update(|_, cx| view.read(cx).reader.clone());
    let text = |win: &mut gpui::VisualTestContext| win.update(|_, cx| reader.read(cx).value());
    let caret = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        let rect = win.debug_bounds("markdown-live").unwrap();
        win.update(|w, cx| {
            reader.update(cx, |r, cx| {
                let at = r.text().byte_to_utf16_idx(r.cursor());
                r.bounds_for_range(at..at, rect, w, cx).unwrap()
            })
        })
    };
    let image = live_markdown::IMAGE_HIT.get().unwrap();
    win.simulate_click(image.center(), Modifiers::default());
    win.simulate_keystrokes("shift-enter");
    let split = raw.replace(&tag, &format!("{tag}<br>"));
    assert_eq!(text(win).as_str(), split);
    let first = caret(win);
    assert!(
        first.top() >= image.bottom() && first.top() < image.bottom() + px(10.),
        "{image:?} {first:?}"
    );
    assert!((first.left() - image.left()).abs() < px(2.));
    assert_eq!(live_markdown::IMAGE_HIT.get(), Some(image));
    win.simulate_input("水电费");
    win.simulate_keystrokes("shift-enter");
    let next = caret(win);
    assert!((next.top() - first.bottom()).abs() < px(1.));
    for preedit in ["s", "s'd", "shui", "shui'dian"] {
        live_markdown::TABLE_TEXT.take();
        win.update(|w, cx| {
            reader.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, preedit, None, w, cx)
            })
        });
        let position = caret(win);
        let visible = live_markdown::TABLE_TEXT.take().unwrap();
        assert!(
            !visible.contains("<img") && !visible.contains(name) && visible.contains(preedit),
            "{visible}"
        );
        assert_eq!(live_markdown::IMAGE_HIT.get(), Some(image));
        assert_eq!(position.top(), next.top());
        assert!(position.left() > next.left());
    }
    win.update(|w, cx| reader.update(cx, |r, cx| r.replace_text_in_range(None, "水电", w, cx)));
    let after = caret(win);
    assert_eq!(after.top(), next.top());
    win.simulate_mouse_move(image.center(), None, Modifiers::default());
    win.simulate_keystrokes("cmd-shift-i");
    win.run_until_parked();
    let panel = win.debug_bounds("image-panel").unwrap();
    assert!(
        (panel.left() - after.left()).abs() < px(3.)
            && (panel.top() - after.bottom() - px(6.)).abs() < px(4.),
        "{panel:?} {after:?}"
    );
    win.simulate_keystrokes("escape");
    win.simulate_click(first.center(), Modifiers::default());
    win.simulate_input("本月");
    let saved = raw.replace(&tag, &format!("{tag}<br>本月水电费<br>水电"));
    assert_eq!(text(win).as_str(), saved);
    win.simulate_keystrokes("cmd-z cmd-shift-z cmd-e");
    answer_dialog(win, "保存并锁定");
    poll_until(&view, win, |s| !s.tools.editing && !s.busy);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    click(win, "source-lock");
    win.run_until_parked();
    assert_eq!(live_markdown::IMAGE_HIT.get(), Some(image));
}

#[gpui::test]
fn alula_image_panel_follows_caret(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    click(win, "new-file");
    win.simulate_input(&format!("标题\n\n{}水电费abc", "明细\n\n".repeat(60)));
    for keys in ["cmd-down", "cmd-up", "cmd-down"] {
        win.simulate_keystrokes(keys);
        win.run_until_parked();
        let caret = win.debug_bounds("block-handle").unwrap().center();
        let area = win.debug_bounds("markdown-live").unwrap();
        win.simulate_mouse_move(area.center(), None, Modifiers::default());
        win.simulate_keystrokes("cmd-shift-i");
        win.run_until_parked();
        let panel = win.debug_bounds("image-panel").unwrap();
        if keys == "cmd-up" {
            assert!(
                (panel.left() - area.left()).abs() < px(6.)
                    && (panel.top() - caret.y - px(20.)).abs() < px(6.),
                "{caret:?} {panel:?}"
            );
        } else {
            assert!(
                panel.left() > area.left() + px(45.)
                    && (caret.y - panel.bottom() - px(20.)).abs() < px(6.),
                "{caret:?} {panel:?}"
            );
        }
        win.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn alula_image_stacked_cell_resize_and_breaks(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::from_pixel(240, 120, image::Rgba([23, 86, 135, 255]))
        .save(repo.path().join("bill.png"))
        .unwrap();
    let path = repo.path().join("stack.md");
    let tag = r#"<img width="160" align="right" src="bill.png">"#;
    let raw = format!(
        "| 单据 | 金额 |\n| --- | --- |\n| ![第一张](bill.png)<br>图一<br>{tag} | 10 |\n\n下一段"
    );
    std::fs::write(&path, &raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    let text = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).reader.read(cx).value())
    };
    let photo = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::IMAGE_HIT.get().unwrap()
    };
    let b = photo(win);
    let bounds = win.debug_bounds("markdown-live").unwrap();
    assert!(
        b.top() >= bounds.top() + px(74.) && b.left() > bounds.left() + px(100.),
        "{b:?} {bounds:?}"
    );
    let first = point(bounds.left() + px(28.), b.top() - px(40.));
    win.simulate_click(first, Modifiers::default());
    win.simulate_keystrokes("shift-enter");
    assert_eq!(text(win).as_str(), raw.replace(")<br>", ")<br><br>"));
    win.simulate_keystrokes("backspace");
    assert_eq!(text(win).as_str(), raw);
    assert_eq!(photo(win), b);
    win.simulate_click(b.center(), Modifiers::default());
    win.simulate_keystrokes("shift-enter");
    win.simulate_input("图二");
    let expected = raw.replace(tag, &format!("{tag}<br>图二"));
    assert_eq!(text(win).as_str(), expected);
    assert_eq!(photo(win), b);
    let caption =
        |win: &mut gpui::VisualTestContext| win.debug_bounds("block-handle").unwrap().center().y;
    let y = caption(win);
    assert!(y > b.bottom() && y < b.bottom() + px(26.));
    let p = b.bottom_left();
    win.simulate_mouse_down(p, Left, Modifiers::default());
    for dx in [30., 80., -20.] {
        let to = p + point(px(-dx), px(dx / 2.));
        win.simulate_mouse_move(to, Left, Modifiers::default());
        let now = photo(win);
        assert!((now.bottom() - b.bottom() - px(dx / 2.)).abs() <= px(1.));
        assert!((caption(win) - y - px(dx / 2.)).abs() <= px(1.));
        assert_eq!(text(win).as_str(), expected);
    }
    win.simulate_keystrokes("escape");
    win.simulate_mouse_up(p, Left, Modifiers::default());
    assert_eq!(photo(win), b);
    assert_eq!(caption(win), y);
}

#[gpui::test]
fn alula_table_horizontal_resize_parity(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("widths.md");
    let raw = "# 清单\n\n| 名称 | 金额 |\n| --- | --- |\n| 水费 | 42 |\n\n正文\n\n| 另一 | 表格 |\n| --- | --- |\n| 电费 | 11 |\n\n末行";
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    let bounds = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::FRAME.with_borrow(|f| f.tables.clone())
    };
    let initial = bounds(win);
    assert_eq!(initial.len(), 4);
    let divider = initial[0].1[1];
    let start = point(divider, initial[0].0.center().y);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    assert_eq!(bounds(win), initial);
    let drag = |win: &mut gpui::VisualTestContext, dx: f32| {
        let pos = start + point(px(dx), px(0.));
        win.simulate_mouse_move(pos, Left, Modifiers::default());
        pos
    };
    win.simulate_mouse_down(start, Left, Modifiers::default());
    drag(win, 80.);
    assert!((bounds(win)[1].1[1] - divider - px(80.)).abs() < px(1.));
    win.simulate_keystrokes("escape");
    win.simulate_mouse_up(start, Left, Modifiers::default());
    assert_eq!(bounds(win), initial);
    win.simulate_mouse_down(start, Left, Modifiers::default());
    let end = drag(win, 210.);
    win.simulate_mouse_up(end, Left, Modifiers::default());
    let wider = bounds(win);
    win.update(|_, cx| {
        let settings = &view.read(cx).settings;
        let bytes = serde_json::to_vec(settings).unwrap();
        let loaded: alula_platform::Settings = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded.markdown_columns, settings.markdown_columns);
        assert_eq!(loaded.markdown_columns.len(), 1);
    });
    assert!(wider[0].1[2] > initial[0].0.right() + px(200.));
    assert_eq!(wider[2].1, initial[2].1);
    assert_eq!(wider[2].0.top(), initial[2].0.top() + px(16.));
    let scroll = |win: &mut gpui::VisualTestContext, dx| {
        win.simulate_event(ScrollWheelEvent {
            position: start,
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    let overflow = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::FRAME.with_borrow(|f| f.overflow.clone())
    };
    win.executor()
        .advance_clock(std::time::Duration::from_millis(1200));
    assert_eq!(overflow(win), vec![(false, true, false)]);
    let grip = point(wider[1].0.left() + px(20.), wider[1].0.bottom() - px(4.));
    let right = grip + point(px(48.), px(0.));
    win.simulate_mouse_move(grip, None, Modifiers::default());
    assert_eq!(overflow(win), vec![(false, true, true)]);
    win.simulate_mouse_down(grip, Left, Modifiers::default());
    win.simulate_mouse_move(right, Left, Modifiers::default());
    assert!(bounds(win)[0].1[1] < wider[0].1[1] - px(45.));
    win.simulate_mouse_up(right, Left, Modifiers::default());
    win.simulate_event(ScrollWheelEvent {
        position: start,
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
        delta: ScrollDelta::Pixels(point(px(0.), px(500.))),
        touch_phase: TouchPhase::Started,
    });
    assert_eq!(bounds(win), wider);
    // A vertical gesture crossing a wide table must not start panning it.
    for (phase, dx, dy) in [
        (TouchPhase::Started, -1., -20.),
        (TouchPhase::Moved, -50., -1.),
    ] {
        win.simulate_event(ScrollWheelEvent {
            position: start,
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            touch_phase: phase,
            ..Default::default()
        });
        win.run_until_parked();
    }
    assert_eq!(bounds(win), wider);
    scroll(win, -120.);
    let moved = bounds(win);
    assert_eq!(overflow(win), vec![(true, true, true)]);
    win.executor()
        .advance_clock(std::time::Duration::from_millis(1200));
    assert_eq!(overflow(win), vec![(true, true, false)]);
    assert_eq!(bounds(win), moved);
    assert!((moved[0].1[1] - wider[0].1[1] + px(120.)).abs() < px(1.));
    assert_eq!(moved[2], wider[2]);
    click(win, "source-lock");
    assert_eq!(bounds(win), moved);
    scroll(win, -500.);
    let last = bounds(win);
    assert_eq!(overflow(win), vec![(true, false, true)]);
    assert!((last[0].1[2] - initial[0].0.right()).abs() < px(1.));
    click(win, "source-lock");
    assert_eq!(bounds(win), last);
    let cell = point(last[1].1[1] + px(11.), last[1].0.center().y);
    win.simulate_click(cell, Modifiers::default());
    win.simulate_input("约");
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            raw.replace("42", "约42")
        )
    });
    win.simulate_keystrokes("cmd-z");
    win.run_until_parked();
    click(win, "source-lock");
    win.simulate_click(last[1].0.center(), Modifiers::default());
    win.simulate_input("只读不能写入");
    scroll(win, 500.);
    assert_eq!(bounds(win), wider);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.modified && !s.tools.editing);
        assert_eq!(s.reader.read(cx).value().as_str(), raw);
    });
    click(win, "close-tab-0");
    win.run_until_parked();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    assert_eq!(bounds(win), wider);
    let reset = point(wider[0].1[1], start.y);
    win.simulate_event(gpui::MouseDownEvent {
        button: Left,
        position: reset,
        click_count: 2,
        ..Default::default()
    });
    win.simulate_mouse_up(reset, Left, Modifiers::default());
    assert_eq!(bounds(win), initial);
    assert!(overflow(win).is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
}

fn open_theme_picker(win: &mut gpui::VisualTestContext) {
    click(win, "markdown-theme-picker");
    win.run_until_parked();
}

#[gpui::test]
fn alula_markdown_theme_dropdown(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    win.run_until_parked();
    let trigger = win
        .debug_bounds("markdown-theme-picker")
        .expect("collapsed theme picker");
    let import = win.debug_bounds("markdown-import").unwrap();
    assert!(
        trigger.right() <= import.left() && (trigger.center().y - import.center().y).abs() < px(2.)
    );
    assert!(win.debug_bounds("markdown-theme-0").is_none());
    let next = win.debug_bounds("markdown-size-plus").unwrap();
    open_theme_picker(win);
    assert!(win.debug_bounds("markdown-checked-0").is_some());
    let first = win.debug_bounds("markdown-theme-0").unwrap();
    assert!(
        first.top() >= trigger.bottom() && first.top() < trigger.bottom() + px(24.),
        "{trigger:?} {first:?}"
    );
    assert_eq!(win.debug_bounds("markdown-size-plus"), Some(next));
    assert!(win.debug_bounds("markdown-remove-默认").is_none());
    win.simulate_keystrokes("down escape");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Settings);
        assert_eq!(s.settings.markdown_theme, 0);
    });
    open_theme_picker(win);
    win.simulate_keystrokes("end up enter");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_theme, 1));
    assert!(win.debug_bounds("markdown-current-暖纸").is_some());
    open_theme_picker(win);
    win.simulate_click(
        trigger.origin - point(px(15.), px(0.)),
        Modifiers::default(),
    );
    win.run_until_parked();
    open_theme_picker(win);
    click(win, "markdown-theme-2");
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_theme, 2));
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert!(view.read(cx).page != Page::Settings));
}

#[gpui::test]
fn alula_markdown_style_import_and_modes(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("style.md");
    let raw = "# 早安\n\n[链接](https://example.org)\n\n> 引用\n\n| 表格 | 单价 |\n|---|---|\n| 数量 | 一 |\n\n结束";
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    let config = repo.path().join("style.json");
    std::fs::write(&config,r##"{"name":"海风","columnWidth":0,"fontSize":18,"light":{"heading":"#237580","link":"#872355","background":"#fafaf4"},"dark":{"heading":"#237580","link":"#872355","background":"#fafaf4"}}"##).unwrap();
    let settings = |win: &mut gpui::VisualTestContext| {
        win.simulate_keystrokes("cmd-,");
        click(win, "settings-markdown");
        win.run_until_parked();
    };
    settings(win);
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![config.clone()])));
    click(win, "markdown-import");
    poll_until(&view, win, |s| s.settings.markdown_size == 18);
    win.simulate_keystrokes("escape");
    let frame = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        live_markdown::FRAME.with_borrow(|f| f.clone())
    };
    let read = frame(win);
    let column = win.debug_bounds("markdown-column").unwrap();
    assert_eq!(column.size.width, px(800.));
    assert_eq!(read.heading, Some(gpui::rgb(0x237580).into()));
    assert_eq!(read.link, Some(gpui::rgb(0x872355).into()));
    assert_eq!(read.paper, gpui::rgb(0xfafaf4).into());
    let url = read.web_link.expect("painted link");
    win.simulate_click(url.center(), Modifiers::default());
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    assert_eq!(read, frame(win));
    assert_eq!(win.debug_bounds("markdown-live").unwrap(), column);
    settings(win);
    std::fs::write(
        &config,
        r##"{"name":"错误","fontSize":20,"light":{"heading":"#xyz"}}"##,
    )
    .unwrap();
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![config])));
    click(win, "markdown-import");
    poll_until(&view, win, |s| s.style_notice.is_some());
    win.update(|_, cx| {
        let p = &view.read(cx).settings;
        assert_eq!(p.markdown_size, 18);
        assert_eq!(p.markdown_theme_name.as_deref(), Some("海风"));
        assert_eq!(p.colors["markdown-light"]["heading"], 0x237580);
    });
    open_theme_picker(win);
    click(win, "markdown-theme-0");
    win.simulate_keystrokes("escape");
    assert_ne!(read.paper, frame(win).paper);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("style.md")).unwrap(),
        raw
    );
}

#[gpui::test]
fn alula_markdown_multiclick_table_and_prose(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::new(160, 80)
        .save(repo.path().join("a.png"))
        .unwrap();
    let raw = "水电费 monthly_bill\n\n| 账单 | 空 | 金额 |\n|---|---|---|\n| <img src=\"a.png\" width=\"160\"><br>地方 费用<br>下行 |  | 42 |\n\n结尾";
    let path = repo.path().join("multi.md");
    std::fs::write(&path, raw).unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| {
        s.rendered.is_some() && !s.busy && picture(0).is_some_and(|b| b.size.height >= px(79.))
    });
    let select = |win: &mut gpui::VisualTestContext, position, count| {
        for click_count in 1..=count {
            win.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position,
                click_count,
                ..Default::default()
            });
            win.simulate_mouse_up(position, gpui::MouseButton::Left, Modifiers::default());
            win.run_until_parked();
        }
        win.update(|w, cx| view.update(cx, |s, cx| raw[s.source_selection(w, cx)].to_string()))
    };
    for mode in ["markdown-column", "markdown-live"] {
        if mode == "markdown-live" {
            click(win, "source-lock");
            win.run_until_parked();
        }
        let area = win.debug_bounds(mode).unwrap();
        let (b, edges) = live_markdown::FRAME.with_borrow(|f| f.tables[1].clone());
        let empty = point(edges[1] + px(32.), b.top() + px(10.));
        assert_eq!(select(win, empty, 2), "");
        assert_eq!(select(win, empty, 3), "");
        let text = point(b.left() + px(17.), b.bottom() - px(37.));
        assert_eq!(select(win, text, 2), "地方");
        assert_eq!(select(win, text, 3), "地方 费用");
        let body = area.origin + point(px(12.), px(12.));
        assert_eq!(select(win, body, 2), "水电费");
        assert_eq!(
            select(win, body + point(px(62.), px(0.)), 2),
            "monthly_bill"
        );
        assert_eq!(select(win, body, 3), "水电费 monthly_bill");
        assert_eq!(select(win, empty, 1), "");
    }
}

#[gpui::test]
fn alula_typora_css_import(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("theme.md");
    std::fs::write(&path, "# 主题\n\n[链接](https://example.org)\n\n正文").unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    let dir=std::env::var_os("ALULA_CSS_FIXTURE").map(std::path::PathBuf::from).unwrap_or_else(||{
        std::fs::write(repo.path().join("vue.css"),"@import 'skip.css'; :root {--green: #42b983} html{font-size:16px} body{color:#34495e;line-height:1.6rem} #write {max-width:860px} a {color:var(--green)} @media print{html{font-size:13px}}").unwrap();
        std::fs::write(repo.path().join("vue-dark.css"),"body {background:#1f1f1f; color: #eee} #write a {color:rgb(66,185,131)}").unwrap();
        repo.path().to_owned()
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![dir.join("vue.css")])));
    click(win, "markdown-import");
    poll_until(&view, win, |s| {
        s.settings.markdown_theme == 3 || s.style_notice.is_some()
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.style_notice, None);
        let p = &s.settings;
        assert_eq!(p.markdown_size, 16);
        assert_eq!(p.markdown_leading, 160);
        assert_eq!(p.colors["markdown-light"]["text"], 0x34495e);
        assert_eq!(p.colors["markdown-dark"]["background"], 0x1f1f1f);
        assert_eq!(p.colors["markdown-dark"]["link"], 0x42b983);
    });
    win.simulate_keystrokes("escape");
    win.run_until_parked();
    assert_eq!(
        win.debug_bounds("markdown-column").unwrap().size.width,
        px(800.)
    );
    let read = live_markdown::FRAME.with_borrow(Clone::clone);
    assert_eq!(read.link, Some(gpui::rgb(0x42b983).into()));
    if std::env::var_os("ALULA_CSS_FIXTURE").is_some() {
        win.update(|_, cx| {
            let p = &view.read(cx).settings;
            assert_eq!(p.markdown_css_scales, [220, 175, 140, 120, 100, 100]);
            assert_eq!(p.colors["markdown-light"]["tableBorder"], 0xdfe2e5);
            assert_eq!(p.colors["markdown-light"]["codeText"], 0xe96900);
            assert_eq!(p.colors["markdown-dark"]["codeText"], 0xf3b37f);
            // #write table thead th overrides the broader thead rule.
            assert_eq!(p.colors["markdown-light"]["tableHeader"], 0xf2f2f2);
            assert_eq!(p.colors["markdown-light"]["tableStripe"], 0xfafafa);
            assert!(p.colors["markdown-dark"].contains_key("tableStripe"));
        });
        assert!((live_markdown::HEADING.get().unwrap().0 - px(35.2)).abs() < px(0.1));
    }
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.run_until_parked();
    assert_eq!(read, live_markdown::FRAME.with_borrow(Clone::clone));
}

#[gpui::test]
fn alula_selection_caption_bounds(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    image::RgbaImage::new(264, 187)
        .save(repo.path().join("cell.png"))
        .unwrap();
    let raw = "| 水电费 |  |  |  |\n|---|---|---|---|\n| <img src=\"cell.png\" width=\"264\"><br>地方<br>水电费 |  |  |  |\n| 水电费 |  |  |  |\n| iii |  |  |  |\n\n水电费";
    let path = repo.path().join("caption.md");
    std::fs::write(&path, raw).unwrap();
    let open = |win: &mut gpui::VisualTestContext| {
        win.update(|w, cx| {
            view.update(cx, |s, cx| s.open_paths(std::slice::from_ref(&path), w, cx))
        });
        poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
        // On reopen the previous frame can still contain the old image until
        // the new document has drawn its loading placeholder.
        poll_until(&view, win, |_| {
            picture(0).is_some_and(|b| b.size.height > px(60.))
        });
    };
    open(win);
    let select = |win: &mut gpui::VisualTestContext, position, count| {
        for click_count in 1..=count {
            win.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position,
                click_count,
                ..Default::default()
            });
            win.simulate_mouse_up(position, gpui::MouseButton::Left, Modifiers::default());
            win.run_until_parked();
        }
    };
    let rects = |win: &mut gpui::VisualTestContext, expected: &str| {
        win.update(|w, cx| {
            view.update(cx, |s, cx| {
                let range = s.source_selection(w, cx);
                assert_eq!(&raw[range.clone()], expected);
                s.reader.read(cx).range_rects(range)
            })
        })
    };
    let reference = win.update(|_, cx| {
        let i = raw.rfind("水电费").unwrap();
        view.read(cx)
            .reader
            .read(cx)
            .range_rects(i..i + "水电".len())[0]
            .size
    });
    let verify = |win: &mut gpui::VisualTestContext, at| {
        let boxes = rects(win, "地方");
        assert_eq!(
            boxes.len(),
            1,
            "unexpected selection below caption: {boxes:?}"
        );
        assert!(
            boxes[0].contains(&at)
                && (boxes[0].size.width - reference.width).abs() < px(1.)
                && boxes[0].size.height == reference.height,
            "caption {at:?}, selection {boxes:?}, expected {reference:?}"
        );
        boxes[0]
    };
    let table = || live_markdown::FRAME.with_borrow(|f| f.tables[1].clone());
    let at = || {
        let (row, edges) = table();
        point(edges[0] + px(17.), row.bottom() - px(37.))
    };
    use gpui::MouseButton::Left;
    for edit in [false, true] {
        if edit {
            click(win, "source-lock");
            win.run_until_parked();
        }
        for count in [2, 3] {
            select(win, at(), count);
            verify(win, at());
        }
        let (_, edges) = table();
        select(win, point(edges[1] + px(25.), at().y), 1);
        assert!(rects(win, "").is_empty());
    }
    // Widen the table as in a note with persisted column widths.
    let (row, edges) = table();
    let divider = point(edges[1], row.center().y);
    let right = divider + point(px(160.), px(0.));
    win.simulate_mouse_down(divider, Left, Modifiers::default());
    win.simulate_mouse_move(right, Left, Modifiers::default());
    win.simulate_mouse_up(right, Left, Modifiers::default());
    win.run_until_parked();
    assert!(table().1[1] > edges[1] + px(150.));
    select(win, at(), 2);
    let before = verify(win, at());
    for dx in [-6., 6.] {
        win.simulate_event(ScrollWheelEvent {
            position: at(),
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        let shifted = verify(win, at());
        assert_eq!(shifted.left(), before.left() + px(dx.min(0.)));
    }
    let start = point(before.right() - px(0.5), before.center().y);
    let end = point(before.left() + px(0.5), before.center().y);
    win.simulate_mouse_down(start, Left, Modifiers::default());
    win.simulate_mouse_move(end, Left, Modifiers::default());
    win.simulate_mouse_up(end, Left, Modifiers::default());
    win.run_until_parked();
    verify(win, at());
    select(win, at(), 2);
    win.simulate_keystrokes("shift-left");
    win.run_until_parked();
    let half = rects(win, "地");
    assert_eq!(half.len(), 1);
    assert!(half[0].size.width < reference.width);
    click(win, "close-tab-0");
    win.run_until_parked();
    open(win);
    select(win, at(), 3);
    verify(win, at());
    assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
}

#[gpui::test]
fn alula_markdown_named_themes(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let store = alula_platform::SettingsStore::new(repo.path().join("settings.json"));
    let path = repo.path().join("note.md");
    std::fs::write(&path, "# 标题\n\n[链接](https://example.org)").unwrap();
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings_store = Some(store.clone());
            s.open_paths(&[path], w, cx)
        })
    });
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    let json = repo.path().join("spring.json");
    let css = repo.path().join("墨色.css");
    std::fs::write(&json,r##"{"name":"春天","fontSize":19,"numberedHeadings":true,"light":{"link":"#129930"},"dark":{"link":"#129930"}}"##).unwrap();
    std::fs::write(
        &css,
        ".markdown-body {max-width: 622px; font-size: 14px} a {color:#435978}",
    )
    .unwrap();
    let settings = |win: &mut gpui::VisualTestContext| {
        win.simulate_keystrokes("cmd-,");
        click(win, "settings-markdown");
        win.run_until_parked();
    };
    settings(win);
    let next_row =
        |win: &mut gpui::VisualTestContext| win.debug_bounds("markdown-size-plus").unwrap().top();
    let empty_top = next_row(win);
    for (file, size) in [(&json, 19), (&css, 14)] {
        win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![file.clone()])));
        click(win, "markdown-import");
        poll_until(&view, win, |s| s.settings.markdown_size == size);
    }
    assert!(win.debug_bounds("markdown-current-墨色").is_some());
    open_theme_picker(win);
    let spring = win
        .debug_bounds("markdown-theme-春天")
        .expect("first theme still visible");
    let ink = win
        .debug_bounds("markdown-theme-墨色")
        .expect("new theme visible");
    assert!(!spring.intersects(&ink));
    assert!(ink.contains(&win.debug_bounds("markdown-checked-3").unwrap().center()));
    assert!(!spring.intersects(&win.debug_bounds("markdown-remove-春天").unwrap()));
    let two_top = next_row(win);
    assert_eq!(two_top, empty_top);
    win.simulate_keystrokes("escape");
    let check = |win: &mut gpui::VisualTestContext, name: &str, size, numbered, width, color| {
        win.simulate_keystrokes("escape");
        win.run_until_parked();
        let p = store.load().unwrap();
        assert_eq!(p.markdown_theme_name.as_deref(), Some(name));
        assert_eq!(
            (
                p.markdown_size,
                p.markdown_numbered,
                win.debug_bounds("markdown-column").unwrap().size.width
            ),
            (size, numbered, px(width))
        );
        assert_eq!(
            live_markdown::FRAME.with_borrow(|f| f.link),
            Some(gpui::rgb(color).into())
        );
        settings(win);
    };
    check(win, "墨色", 14, false, 800., 0x435978);
    open_theme_picker(win);
    click(win, "markdown-theme-春天");
    check(win, "春天", 19, true, 800., 0x129930);
    open_theme_picker(win);
    click(win, "markdown-theme-1");
    open_theme_picker(win);
    click(win, "markdown-theme-墨色");
    check(win, "墨色", 14, false, 800., 0x435978);
    let remove = |win: &mut gpui::VisualTestContext, id, answer: &str| {
        open_theme_picker(win);
        click(win, id);
        assert!(win.update(|w, cx| {
            super::super::prompt::active(w, cx)
                .unwrap()
                .read(cx)
                .title
                .contains(id.trim_start_matches("markdown-remove-"))
        }));
        answer_dialog(win, answer);
        win.run_until_parked();
    };
    remove(win, "markdown-remove-春天", "取消");
    assert!(store.load().unwrap().markdown_themes.contains_key("春天"));
    remove(win, "markdown-remove-春天", "删除");
    assert!(!store.load().unwrap().markdown_themes.contains_key("春天"));
    assert_eq!(next_row(win), empty_top);
    check(win, "墨色", 14, false, 800., 0x435978);
    remove(win, "markdown-remove-墨色", "删除");
    let p = store.load().unwrap();
    assert_eq!(
        (
            p.markdown_theme,
            p.markdown_size,
            p.markdown_measure,
            p.markdown_wide
        ),
        (0, 16, 50, false)
    );
    assert_eq!(p.markdown_theme_name, None);
    assert!(json.is_file() && css.is_file());
    win.simulate_keystrokes("escape");
    settings(win);
    assert!(p.markdown_themes.is_empty());
    assert_eq!(next_row(win), empty_top);
    assert!(win.debug_bounds("markdown-remove-默认").is_none());
}

#[gpui::test]
fn alula_markdown_theme_batch(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let light = path.join("paper.css");
    let dark = path.join("paper-dark.css");
    let note = path.join("note.json");
    let bad = path.join("invalid.json");
    std::fs::write(&light, "body {color:#112233; font-size:17px}").unwrap();
    std::fs::write(&dark, "body {color:#aabbcc}").unwrap();
    std::fs::write(&note, r#"{"name":"Note","fontSize":20}"#).unwrap();
    std::fs::write(&bad, "invalid").unwrap();
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    let import = |win: &mut gpui::VisualTestContext, paths| {
        win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(paths)));
        click(win, "markdown-import");
        win.run_until_parked();
    };
    import(win, vec![light, dark, note.clone(), bad]);
    poll_until(&view, win, |s| s.style_notice.is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.style_notice.as_ref().unwrap().contains("invalid.json"));
        assert_eq!(s.settings.markdown_themes.len(), 2);
        assert_eq!(s.settings.markdown_size, 17);
        assert_eq!(s.settings.colors["markdown-dark"]["text"], 0xaabbcc);
    });
    open_theme_picker(win);
    click(win, "markdown-theme-Note");
    std::fs::write(&note, r#"{"name":"Note","fontSize":22}"#).unwrap();
    import(win, vec![note]);
    poll_until(&view, win, |s| s.settings.markdown_size == 22);
    open_theme_picker(win);
    click(win, "markdown-theme-paper");
    win.update(|_, cx| {
        let p = &view.read(cx).settings;
        assert_eq!(p.markdown_themes.len(), 2);
        assert_eq!(p.markdown_size, 17);
    });
    open_theme_picker(win);
    click(win, "markdown-theme-Note");
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_size, 22));
}

#[gpui::test]
fn alula_markdown_theme_scroll(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let dir = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(config.path().join("settings.json"));
    win.update(|_, cx| view.update(cx, |s, _| s.settings_store = Some(store.clone())));
    let paths = (0..12)
        .map(|i| {
            let path = dir.path().join(format!("paper-{i:02}.css"));
            std::fs::write(&path, format!("body {{font-size:{}px}}", i + 12)).unwrap();
            path
        })
        .collect();
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(paths)));
    click(win, "markdown-import");
    poll_until(&view, win, |s| s.settings.markdown_themes.len() == 12);
    open_theme_picker(win);
    let list = win.debug_bounds("markdown-theme-list").unwrap();
    assert!(list.size.height <= px(250.));
    let scroll = |win: &mut gpui::VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: list.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    };
    scroll(win, -500.);
    assert_eq!(win.debug_bounds("markdown-theme-list"), Some(list));
    assert!(
        list.contains(
            &win.debug_bounds("markdown-theme-paper-11")
                .unwrap()
                .center()
        )
    );
    click(win, "markdown-theme-paper-11");
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_size, 23));
    assert!(win.simulate_close());
    drop(dir);
    let (view, win) = super::config::configured_workspace(cx, store);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    win.run_until_parked();
    open_theme_picker(win);
    assert!(
        list.contains(
            &win.debug_bounds("markdown-theme-paper-11")
                .unwrap()
                .center()
        )
    );
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).settings.markdown_theme_name.as_deref(),
            Some("paper-11")
        )
    });
    scroll(win, 500.);
    assert!(
        list.contains(
            &win.debug_bounds("markdown-theme-paper-00")
                .unwrap()
                .center()
        )
    );
    click(win, "markdown-theme-paper-00");
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_size, 12));
    open_theme_picker(win);
    win.simulate_keystrokes("end");
    win.run_until_parked();
    assert!(
        list.contains(
            &win.debug_bounds("markdown-theme-paper-11")
                .unwrap()
                .center()
        )
    );
    win.simulate_keystrokes("home");
    win.run_until_parked();
    assert!(list.contains(&win.debug_bounds("markdown-theme-0").unwrap().center()));
    win.simulate_keystrokes("enter");
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_theme, 0));
}

#[gpui::test]
fn alula_markdown_css_library_files(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = super::config::configured_workspace(cx, store.clone());
    let root = source.path();
    std::fs::create_dir(root.join("styles")).unwrap();
    let day = root.join("sea.css");
    let night = root.join("sea-dark.css");
    let base = root.join("styles/base.css");
    let original =
        "@import 'styles/base.css';\r\n/* keep all comments */\r\n#write a{color:#3677aa}";
    std::fs::write(&day, original).unwrap();
    std::fs::write(&night, "body {color: #eee; background: #102030}").unwrap();
    std::fs::write(&base, "body {font-size:18px; color:#424242}").unwrap();
    std::fs::write(root.join("private.txt"), "do not copy").unwrap();
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    let import = |win: &mut gpui::VisualTestContext, path: &std::path::Path| {
        win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![path.to_owned()])));
        click(win, "markdown-import");
    };
    import(win, &day);
    poll_until(&view, win, |s| {
        s.settings.markdown_theme == 3 || s.style_notice.is_some()
    });
    let themes = dir.path().join("themes");
    let folder = || {
        let items = std::fs::read_dir(&themes)
            .expect("managed theme directory")
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(items.len(), 1);
        items[0].clone()
    };
    let saved = folder();
    for file in [&day, &night, &base] {
        assert_eq!(
            std::fs::read(saved.join(file.strip_prefix(root).unwrap())).unwrap(),
            std::fs::read(file).unwrap()
        );
    }
    assert!(!saved.join("private.txt").exists());
    let p = store.load().unwrap();
    assert_eq!(p.markdown_size, 18);
    assert_eq!(p.colors["markdown-dark"]["background"], 0x102030);
    // A failed settings write must roll back the staged directory.
    let backup = std::fs::read(store.path()).unwrap();
    std::fs::write(store.path(), "{").unwrap();
    std::fs::write(&day, "body {font-size:21px;color:black}").unwrap();
    import(win, &day);
    poll_until(&view, win, |s| {
        s.style_notice
            .as_deref()
            .is_some_and(|msg| msg.contains("无法保存主题"))
    });
    assert_eq!(folder(), saved);
    win.update(|_, cx| assert_eq!(view.read(cx).settings.markdown_size, 18));
    std::fs::write(store.path(), backup).unwrap();
    std::fs::write(&day, "bad").unwrap();
    import(win, &day);
    poll_until(&view, win, |s| {
        s.style_notice
            .as_deref()
            .is_some_and(|msg| msg.contains("导入失败"))
    });
    assert_eq!(
        std::fs::read_to_string(saved.join("sea.css")).unwrap(),
        original
    );
    std::fs::write(&day, "body {font-size:19px;color:#456}").unwrap();
    import(win, &day);
    poll_until(&view, win, |s| s.settings.markdown_size == 19);
    let saved = folder();
    assert!(!saved.join("styles/base.css").exists());
    assert!(win.simulate_close());
    let (_, win) = super::config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    for answer in ["取消", "删除"] {
        open_theme_picker(win);
        click(win, "markdown-remove-sea");
        assert!(has_dialog(win));
        answer_dialog(win, answer);
        win.run_until_parked();
        assert_eq!(saved.exists(), answer == "取消");
        assert!(day.is_file() && night.is_file() && base.is_file());
    }
    assert!(store.load().unwrap().markdown_themes.is_empty());
}

#[gpui::test]
fn alula_markdown_theme_font_resources(cx: &mut TestAppContext) {
    use std::{fs, path::PathBuf};
    let data = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(data.path().join("settings.json"));
    let (view, win) = super::config::configured_workspace(cx, store.clone());
    let path = source.path().join("books.css");
    let font = std::env::var_os("ALULA_FONT_FIXTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"));
    let alias = if font.extension().is_some_and(|ext| ext == "woff2") {
        "Lato"
    } else {
        "Arial"
    };
    let file = format!("sample.{}", font.extension().unwrap().to_string_lossy());
    fs::create_dir(source.path().join("styles")).unwrap();
    fs::write(&path,"@import url('styles/fonts.css'); body {font-family: 'Book Face', sans-serif; color:#234} pre {font-family:'Book Face'}").unwrap();
    fs::write(source.path().join("styles/fonts.css"),format!("@font-face {{font-family:'Book Face';src:url('../{file}?v1')}} @font-face {{font-family:'Other';src:url('https://fonts.example.org/other.woff2')}}")).unwrap();
    if font.is_file() {
        fs::copy(&font, source.path().join(&file)).unwrap();
    }
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![path])));
    click(win, "markdown-import");
    win.run_until_parked();
    assert!(has_dialog(win));
    answer_dialog(win, "仅使用本地字体");
    poll_until(&view, win, |s| s.settings.markdown_theme == 3);
    win.update(|_, cx| assert!(view.read(cx).style_warning.is_some()));
    let p = store.load().unwrap();
    let folder = store.themes_dir().join(&p.markdown_sources["books"]);
    if font.is_file() {
        assert_eq!(
            fs::read(folder.join(&file)).unwrap(),
            fs::read(&font).unwrap()
        );
        assert_eq!(p.markdown_font.as_deref(), Some(alias));
        assert_eq!(p.markdown_mono.as_deref(), Some(alias));
    }
    assert!(win.simulate_close());
    drop(source);
    let (view, win) = super::config::configured_workspace(cx, store.clone());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.style_warning, None);
        assert_eq!(s.settings.markdown_font, p.markdown_font);
    });
    assert!(!has_dialog(win));
    if font.is_file() {
        assert!(win.simulate_close());
        let mut changed = fs::read(folder.join(&file)).unwrap();
        changed.push(0);
        fs::write(folder.join(&file), changed).unwrap();
        let (view, win) = super::config::configured_workspace(cx, store);
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.style_warning.is_some());
            assert!(s.loaded_theme_fonts.is_empty());
            assert_eq!(s.settings.colors["markdown-light"]["text"], 0x223344);
        });
        assert!(!has_dialog(win));
    }
}

#[gpui::test]
fn alula_markdown_theme_variable_palette(cx: &mut TestAppContext) {
    use std::{fs, path::PathBuf};
    let data = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let css=std::env::var_os("ALULA_CSS_FIXTURE").map(PathBuf::from)
        .filter(|d|d.join("drake-material.css").is_file())
        .unwrap_or_else(||{
            fs::write(source.path().join("drake-material.css"),r#"
                @import url(./drake/font.css);
                @include-when-export url('https://example.org/export?a=1;2');
                :root {--text-color:#b3bec4; --bg-color:#283237; --accent:#429488;--link:var(--accent);--header:#2e3a40;--edge:#37474f}
                body{color:var(--text-color)}
                #write a {color:var(--link)}
                #write table thead th{background-color:var(--header)}
                table td{border:.1em solid var(--edge)}
            "#).unwrap();
            source.path().to_owned()
        });
    let store = alula_platform::SettingsStore::new(data.path().join("settings.json"));
    let (view, win) = super::config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    let mut selected = vec![css.join("drake-material.css")];
    if css.join("vue.css").is_file() {
        selected.push(css.join("vue.css"));
    }
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(selected)));
    click(win, "markdown-import");
    poll_until(&view, win, |s| {
        s.settings.markdown_theme == 3 || s.style_notice.is_some()
    });
    let p = store.load().unwrap();
    let palette = &p.markdown_themes["drake-material"].light;
    for (key, value) in [
        ("background", 0x283237),
        ("text", 0xb3bec4),
        ("link", 0x429488),
        ("tableHeader", 0x2e3a40),
        ("tableBorder", 0x37474f),
    ] {
        assert_eq!(palette.get(key), Some(&value), "{key} {palette:?}");
    }
    assert_eq!(palette, &p.markdown_themes["drake-material"].dark);
    for (name, id) in &p.markdown_sources {
        let file = format!("{name}.css");
        assert_eq!(
            fs::read(store.themes_dir().join(id).join(&file)).unwrap(),
            fs::read(css.join(file)).unwrap()
        );
    }
}

#[gpui::test]
fn alula_markdown_layout_survives_themes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = super::config::configured_workspace(cx, store.clone());
    win.simulate_resize(gpui::size(px(1800.), px(920.)));
    let path = dir.path().join("note.md");
    std::fs::write(&path, "# 宽度\n\n正文").unwrap();
    let css = dir.path().join("paper.css");
    std::fs::write(
        &css,
        "#write{max-width:1200px;margin:0;padding:60px;font-size:20px;color:#583}",
    )
    .unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, win, |s| s.rendered.is_some() && !s.busy);
    let settings = |win: &mut gpui::VisualTestContext| {
        win.simulate_keystrokes("cmd-,");
        click(win, "settings-markdown");
    };
    let column = |win: &mut gpui::VisualTestContext| {
        win.simulate_keystrokes("escape");
        win.run_until_parked();
        win.debug_bounds("markdown-column").unwrap()
    };
    settings(win);
    click(win, "markdown-width-1");
    let wide = column(win);
    assert_eq!(wide.size.width, px(1088.));
    settings(win);
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![css])));
    click(win, "markdown-import");
    poll_until(&view, win, |s| s.settings.markdown_theme == 3);
    assert_eq!(column(win), wide);
    settings(win);
    click(win, "markdown-width-2");
    let full = column(win);
    assert!(full.size.width > wide.size.width);
    for name in ["markdown-theme-0", "markdown-theme-paper"] {
        settings(win);
        open_theme_picker(win);
        click(win, name);
        assert_eq!(column(win), full);
    }
    assert!(win.simulate_close());
    let mut p = store.load().unwrap();
    assert!(p.markdown_wide);
    p.select_markdown_theme(0, None);
    assert!(p.markdown_wide);
}

#[gpui::test]
fn alula_markdown_untrusted_fonts_are_optional(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = super::config::configured_workspace(cx, store.clone());
    let css = dir.path().join("paper.css");
    std::fs::write(
        &css,
        "@font-face{font-family:Sample;src:url('sample.ttf')}body{color:#456;font-family:Sample}",
    )
    .unwrap();
    std::fs::write(dir.path().join("sample.ttf"), "sample").unwrap();
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-markdown");
    win.update(|_, cx| view.update(cx, |s, _| s.style_choice = Some(vec![css])));
    click(win, "markdown-import");
    win.run_until_parked();
    assert!(has_dialog(win));
    answer_dialog(win, "仅用系统字体");
    poll_until(&view, win, |s| s.settings.markdown_theme == 3);
    let p = store.load().unwrap();
    assert_eq!(p.colors["markdown-light"]["text"], 0x445566);
    assert!(
        !store
            .themes_dir()
            .join(&p.markdown_sources["paper"])
            .join("sample.ttf")
            .exists()
    );
}
