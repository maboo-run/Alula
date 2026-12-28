use super::{markdown_editing::note, *};
use crate::ui::live_markdown::{self, FRAME};
use gpui::VisualTestContext;
use gpui_component::{Theme, ThemeMode};

#[gpui::test]
fn markdown_inline_math_body_scale_wrap_and_edit(cx: &mut TestAppContext) {
    let raw = concat!(
        "金额 $100，另收 $200。\n\n",
        r"行内 $e^{i\pi}+1=0$ 和二次方程求根公式 $x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$。",
        "\n下一行\n\n",
        "| 例子 | 内容 |\n|---|---|\n",
        r"|求和|上行<br>$\sum_{n=1}^{10} n$|",
        "\n\n末尾"
    );
    let (view, win, repo) = note(cx, raw);
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        let formulas = FRAME.with_borrow(|f| f.formulas.clone());
        assert_eq!(formulas.len(), 3, "{formulas:?}");
        let [(.., simple, _), (at, fraction, em), (.., sum, _)] = formulas[..] else {
            unreachable!()
        };
        assert_eq!(at, raw.find("$x =").unwrap());
        assert!(
            fraction.size.height > em * 2. && fraction.size.width > em * 7.,
            "{formulas:?}"
        );
        assert!(
            simple.size.height < em * 1.8 && sum.size.height > em * 2.,
            "{formulas:?}"
        );
        let column = win.debug_bounds("markdown-column").unwrap();
        assert!(fraction.right() <= column.right() + px(1.));
        win.update(|_, cx| {
            let reader = view.read(cx).reader.read(cx);
            let rect = |word: &str| {
                let at = raw.find(word).unwrap();
                reader.range_rects(at..at + word.len())[0]
            };
            assert!(rect("下一行").top() >= fraction.bottom());
            assert!(rect("上行").bottom() <= sum.top());
            assert!(rect("末尾").top() >= sum.bottom());
            assert_eq!(reader.value().as_str(), raw);
        });
        fraction
    };
    let wide = check(win);
    win.update(|_, cx| {
        let at = raw.find("行内").unwrap();
        let label = view
            .read(cx)
            .reader
            .read(cx)
            .range_rects(at..at + "行内".len())[0];
        assert!(
            (label.center().y - wide.center().y).abs() < px(1.),
            "{label:?} {wide:?}"
        );
    });
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        win.update(|w, cx| Theme::change(mode, Some(w), cx));
        let rect = check(win);
        assert_eq!(rect.size, wide.size);
    }
    win.simulate_resize(size(px(800.), px(950.)));
    let narrow = check(win);
    assert_eq!(narrow.size, wide.size);
    click(win, "source-lock");
    let rect = check(win);
    win.simulate_click(rect.center(), Modifiers::default());
    win.run_until_parked();
    FRAME.with_borrow(|f| assert_eq!(f.formulas.len(), 2));
    win.simulate_input("Q");
    win.update(|_, cx| {
        let value = view.read(cx).reader.read(cx).value();
        let at = value.find('Q').unwrap();
        assert!(at > raw.find("$x =").unwrap() && at < raw.find("$。").unwrap());
    });
    win.simulate_keystrokes("cmd-z cmd-down");
    check(win);
    click(win, "markdown-toggle");
    click(win, "markdown-toggle");
    check(win);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        raw
    );
}

#[gpui::test]
fn markdown_inline_long_document_counts_latest_revision(cx: &mut TestAppContext) {
    let raw = "中文 Rust\n".repeat(3000);
    assert!(raw.len() >= live_markdown::ASYNC_THRESHOLD);
    let (view, win, _repo) = note(cx, &raw);
    let settle = |win: &mut VisualTestContext, id: &'static str| {
        win.run_until_parked();
        win.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        win.run_until_parked();
        let count = win.debug_bounds(id).unwrap();
        assert!(count.right() <= win.debug_bounds("markdown-export").unwrap().left());
    };
    settle(win, "markdown-count-9000-18000");
    click(win, "source-lock");
    click(win, "markdown-toggle");
    win.simulate_keystrokes("cmd-down");
    win.simulate_input("文");
    win.run_until_parked();
    win.simulate_input("本 Go");
    settle(win, "markdown-count-9003-18004");
    win.simulate_input("字");
    win.run_until_parked();
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("Hello 上海");
    settle(win, "markdown-count-3-7");
    win.update(|_, cx| {
        assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "Hello 上海");
    });
}

#[gpui::test]
fn markdown_inline_keycaps_and_toc_keep_source_offsets(cx: &mut TestAppContext) {
    let raw = "# 正文 **:sparkles:** 和 `:smile:`\n\n[TOC]\n\n按 <kbd>⌘</kbd>+<KBD>E</KBD> 或 `E`。\n\n末尾";
    let (view, win, _repo) = note(cx, raw);
    win.run_until_parked();
    let toc = FRAME.with_borrow(|f| {
        assert_eq!(f.toc[0].0, "正文 ✨ 和 :smile:");
        f.toc[0].1
    });
    win.simulate_click(toc.center(), Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor(),
            raw.find("正文").unwrap()
        )
    });
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        let keys = FRAME.with_borrow(|f| f.keycaps.clone());
        assert_eq!(keys.len(), 2);
        assert!(keys[0].right() < keys[1].left());
        win.update(|_, cx| {
            let reader = view.read(cx).reader.read(cx);
            let at = raw.find(">E").unwrap() + 1;
            let letter = reader.range_rects(at..at + 1)[0];
            assert!(keys[1].left() < letter.left() && letter.right() < keys[1].right());
        });
        keys[1]
    };
    check(win);
    click(win, "source-lock");
    let key = check(win);
    win.simulate_click(key.center(), Modifiers::default());
    win.simulate_input("F");
    win.update(|_, cx| {
        let text = view.read(cx).reader.read(cx).value();
        assert!(
            text.contains("<KBD>EF</KBD>") || text.contains("<KBD>FE</KBD>"),
            "{text}"
        );
    });
    win.simulate_keystrokes("cmd-z cmd-down");
    check(win);
    click(win, "source-lock");
    check(win);
}

#[gpui::test]
fn markdown_inline_counts_update_in_read_live_source_and_split(cx: &mut TestAppContext) {
    let raw = "中文 Hello 🌍";
    let (view, win, repo) = note(cx, raw);
    let check = |win: &mut VisualTestContext, id: &'static str| {
        win.run_until_parked();
        let count = win.debug_bounds(id).expect("文档统计");
        assert!(count.size.width > px(55.));
        assert!(count.right() <= win.debug_bounds("markdown-export").unwrap().left());
    };
    check(win, "markdown-count-3-8");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.simulate_input(" Rust字");
    check(win, "markdown-count-5-13");
    click(win, "markdown-toggle");
    check(win, "markdown-count-5-13");
    win.simulate_keystrokes("cmd-z");
    check(win, "markdown-count-3-8");
    click(win, "markdown-split");
    win.simulate_keystrokes("shift-cmd-z");
    check(win, "markdown-count-5-13");
    win.simulate_keystrokes("cmd-z");
    check(win, "markdown-count-3-8");
    click(win, "markdown-split");
    click(win, "close-tab-0");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.tools.statistics.is_none(),
            "selected {:?}, dirty {}, prompt {}",
            s.selected,
            s.tools.modified,
            s.tools.save_prompt
        );
    });
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.content_loaded);
    check(win, "markdown-count-3-8");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        raw
    );
}
