// These tests use GPUI's in-memory TestPlatform and a workspace with no settings store.
use super::{Dialog, Overlay, Page, Workspace, motion::TerminalHost};
use gpui::{
    AppContext, Focusable, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase,
    point, px, size,
};
use gpui_component::{ActiveTheme, Root};
use std::sync::Arc;

#[gpui::test]
fn workbench_events(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    check_interactions(&view, cx);
}
pub(super) fn workspace(
    cx: &mut TestAppContext,
) -> (gpui::Entity<Workspace>, &mut gpui::VisualTestContext) {
    cx.update(gpui_component::init);
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let view = cx.new(|cx| Workspace::new(None, w, cx));
        view.read(cx).focus_handle(cx).focus(w);
        workspace = Some(view.clone());
        Root::new(view, w, cx)
    });
    let view = workspace.unwrap();
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    (view, cx)
}
fn check_interactions(view: &gpui::Entity<Workspace>, cx: &mut gpui::VisualTestContext) {
    let plus = cx.debug_bounds("add-project").unwrap();
    cx.simulate_click(plus.center(), Modifiers::default());
    let picker = cx.debug_bounds("project-picker").unwrap();
    assert!(picker.top() >= plus.bottom() - px(2.));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    cx.simulate_click(plus.center(), Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Projects));
    cx.simulate_click(point(px(870.), px(600.)), Modifiers::default());
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert!(s.overlay == Overlay::None);
            assert!(!s.unsaved_edits(cx));
            s.show_dialog(Dialog::GoLine, w, cx);
        })
    });
    cx.run_until_parked();
    let card = cx.debug_bounds("dialog-card").unwrap();
    assert!(card.size.width <= px(265.) && card.size.height < px(200.));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            assert!(s.dialog == Dialog::None);
            s.files = Arc::new(vec!["a/b/c.rs".into(), "d.rs".into()]);
            s.rebuild_tree(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let expand = cx.debug_bounds("expand-all").unwrap();
    cx.simulate_click(expand.center(), Modifiers::default());
    assert!(cx.debug_bounds("file-3").is_some());
    let collapse = cx.debug_bounds("collapse-all").unwrap();
    cx.simulate_click(collapse.center(), Modifiers::default());
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.tree.len(), 2);
            s.page = Page::Compare;
            s.selected = Some("a/b/c.rs".into());
            s.content_loaded = true;
            s.content = "x".repeat(220);
            s.old_text = "y".repeat(220);
            s.set_rows(alula_code::diff(&s.old_text, &s.content));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let row = cx.debug_bounds("diff-0").unwrap();
    let right = cx.debug_bounds("text-1").unwrap().left();
    let left = cx.debug_bounds("text-0").unwrap().left();
    cx.simulate_event(ScrollWheelEvent {
        position: row.origin + point(px(115.), px(8.)),
        delta: ScrollDelta::Pixels(point(px(-85.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.update(|_, cx| {
        let display = &view.read(cx).display;
        assert_eq!(display.offset.get(), 85.);
    });
    assert_eq!(cx.debug_bounds("text-0").unwrap().left(), left - px(85.));
    assert_eq!(cx.debug_bounds("text-1").unwrap().left(), right - px(85.));
    cx.simulate_event(ScrollWheelEvent {
        position: row.origin + point(px(115.), px(8.)),
        delta: ScrollDelta::Pixels(point(px(190.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).display.offset.get(), 0.));

    cx.simulate_event(ScrollWheelEvent {
        position: row.center() + point(px(90.), px(0.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-62.))),
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
        touch_phase: TouchPhase::Started,
    });
    assert_eq!(cx.debug_bounds("text-1").unwrap().left(), right - px(62.));
    assert_eq!(cx.debug_bounds("text-0").unwrap().left(), left - px(62.));
    let layout = cx.debug_bounds("diff-layout").unwrap();
    cx.simulate_click(layout.center(), Modifiers::default());
    assert!(cx.debug_bounds("diff-1").unwrap().top() >= row.bottom() - px(1.));
    cx.simulate_click(layout.center(), Modifiers::default());
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            assert!(!s.unified);
            s.page = Page::Code;
            s.selected = Some("a.rs".into());
            for name in ["a.rs", "b.rs", "c.rs"] {
                s.reading
                    .tabs
                    .open(std::path::Path::new(name), crate::tabs::Open::Keep);
            }
            s.tools.modified = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let close = cx.debug_bounds("close-tab-1").unwrap();
    cx.simulate_click(close.center(), Modifiers::default());
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.reading.tabs.paths().len(), 2);
            s.close_tabs(std::path::Path::new("a.rs"), crate::tabs::Close::All, w, cx);
            assert_eq!(s.reading.tabs.paths().len(), 2);
        })
    });
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.confirm_quit(w, cx);
        })
    });
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.tools.modified = false;
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.content = "a".repeat(100000);
            s.reader.update(cx, |r, cx| r.set_value("active", w, cx));
            cx.notify()
        })
    });
    cx.run_until_parked();
    let tab = cx.debug_bounds("tab-container-0").unwrap().center();
    cx.simulate_mouse_down(tab, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(tab, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("up enter");
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.poll(w, cx);
            assert!(s.reading.tabs.paths().is_empty());
            assert!(s.reader.read(cx).value().is_empty());
            assert_eq!(s.content.capacity(), 0);
        })
    });
    #[cfg(unix)]
    {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.root = Some(dir.path().into());
                s.new_terminal(w, cx);
            })
        });
        cx.run_until_parked();
        let add = cx.debug_bounds("new-terminal").unwrap();
        let tab = cx.debug_bounds("select-terminal-0").unwrap();
        assert!((add.left() - tab.right()).abs() < px(18.));
        cx.simulate_click(add.center(), Modifiers::default());
        let add_after = cx.debug_bounds("new-terminal").unwrap();
        assert!(add_after.left() > add.left() + px(40.));
        let close = cx.debug_bounds("close-terminal-0").unwrap();
        cx.simulate_click(close.center(), Modifiers::default());
        assert!(!has_dialog(cx));
        assert!(cx.debug_bounds("new-terminal").unwrap().left() <= add.left() + px(1.));
        assert!(cx.debug_bounds("select-terminal-0").is_some());
    }
    assert!(cx.simulate_close());
    assert!(!has_dialog(cx));
}

#[gpui::test]
fn branch_log_and_line_authors(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.name", "First"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "core.hooksPath", ".git/hooks"]);
    std::fs::create_dir_all(dir.path().join("src/sub")).unwrap();
    let repo = alula_core::Repository::open(dir.path()).unwrap();
    let file = std::path::Path::new("src/sub/shared.rs");
    for (name, text) in [("main", "first"), ("side", "second")] {
        if name == "side" {
            git(&["switch", "-c", "side"]);
            git(&["config", "user.name", "Second"]);
        }
        std::fs::write(dir.path().join(file), format!("// {text}\n")).unwrap();
        repo.stage(file).unwrap();
        repo.commit(text).unwrap();
    }
    git(&["switch", "main"]);
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.root = Some(repo.root().to_path_buf());
            s.snapshot = Some(repo.snapshot().unwrap());
            s.nav(Page::Changes, cx);
        })
    });
    cx.run_until_parked();
    let bar = cx.debug_bounds("drawer").unwrap();
    cx.simulate_click(bar.center(), Modifiers::default());
    let wait = |cx: &mut gpui::VisualTestContext, ready: fn(&Workspace) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if cx.update(|w, cx| {
                view.update(cx, |s, cx| {
                    s.poll(w, cx);
                    assert!(std::time::Instant::now() < deadline, "{}", s.status);
                    ready(s)
                })
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.run_until_parked();
    };
    wait(cx, |s| s.history.len() == 2);
    let author = cx.debug_bounds("log-query").unwrap().center();
    cx.simulate_click(author, Modifiers::default());
    cx.simulate_input("TEST@EXAMPLE");
    cx.simulate_keystrokes("enter");
    wait(cx, |s| {
        !s.history_loading && s.history.len() == 2 && !s.timeline.query.is_empty()
    });
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("secon");
    cx.simulate_keystrokes("enter");
    wait(cx, |s| {
        !s.history_loading && s.history.len() == 1 && s.history[0].author == "Second"
    });
    cx.simulate_keystrokes("cmd-a backspace");
    wait(cx, |s| !s.history_loading && s.history.len() == 2);
    let first = cx.debug_bounds("history-0").unwrap();
    cx.simulate_click(first.center(), Modifiers::default());
    wait(cx, |s| s.page == Page::History && s.content_loaded);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.content, "// second\n");
        assert_eq!(s.comparison.tree.len(), 3);
        assert_eq!(s.comparison.tree[2].depth, 2);
    });
    let menu = |selector: &'static str, keys: &str, cx: &mut gpui::VisualTestContext| {
        let p = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
        cx.update(|_, cx| assert!(view.read(cx).tools.menu.is_some()));
        cx.simulate_keystrokes(keys);
    };
    assert!(cx.debug_bounds("blame").is_none());
    menu("cell-1-1", "down enter", cx);
    wait(cx, |s| s.display.authors.is_some());
    assert!(
        cx.debug_bounds("author-0").unwrap().right() < cx.debug_bounds("author-1").unwrap().left()
    );
    for (author, tip) in [("author-0", "commit-tip-0"), ("author-1", "commit-tip-1")] {
        let pos = cx.debug_bounds(author).unwrap().center();
        cx.simulate_mouse_move(pos, None, Modifiers::default());
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(850));
        cx.run_until_parked();
        assert!(
            cx.debug_bounds(tip).is_some_and(|b| b.size.width > px(10.)),
            "{tip}"
        );
    }
    menu("cell-0-1", "down enter", cx);
    cx.update(|_, cx| assert!(view.read(cx).display.authors.is_none()));
    let second = cx.debug_bounds("history-1").unwrap();
    cx.simulate_click(second.center(), Modifiers::default());
    wait(cx, |s| s.content == "// first\n");
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.comparison.base = "refs/heads/side".into();
            s.nav(Page::Compare, cx);
        })
    });
    wait(cx, |s| {
        s.content_loaded && s.comparison.authors[1] == "First"
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.comparison.authors, ["Second", "First"]);
        assert_eq!(s.comparison.tree.len(), 3);
    });
    let collapse = cx.debug_bounds("collapse-all").unwrap();
    cx.simulate_click(collapse.center(), Modifiers::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).comparison.tree.len(), 1));
    let locate = cx.debug_bounds("locate-active").unwrap();
    cx.simulate_click(locate.center(), Modifiers::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).comparison.tree.len(), 3));
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().is_empty()));
    menu("cell-0-1", "down down enter", cx);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            "// second\n"
        )
    });
    cx.update(|w, cx| view.update(cx, |s, cx| s.preview_diff(None, w, cx)));
    cx.run_until_parked();
    menu("cell-0-1", "up enter", cx);
    wait(cx, |s| {
        s.page == Page::History
            && s.content_loaded
            && s.history_anchor
                .as_ref()
                .is_some_and(|r| r.author == "Second")
    });
    menu("cell-0-1", "down enter", cx);
    wait(cx, |s| s.display.authors.is_some());
    menu("cell-0-1", "up up enter", cx);
    wait(cx, |s| {
        s.content_loaded
            && s.history_anchor
                .as_ref()
                .is_some_and(|r| r.author == "First")
            && s.content == "// first\n"
    });
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.files = Arc::new(vec![file.to_owned()]);
            cx.notify()
        })
    });
    cx.run_until_parked();
    menu("cell-1-1", "down down down enter", cx);
    wait(cx, |s| s.page == Page::Code && s.content_loaded);
    assert!(cx.simulate_close());
}

#[gpui::test]
fn copy_from_reader_menu(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = tempfile::tempdir().unwrap();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.root = Some(dir.path().into());
            s.selected = Some("src/文件.rs".into());
            s.content_loaded = true;
            s.content = "first\n    第二行\nlast".into();
            s.reader
                .update(cx, |r, cx| r.set_value(s.content.clone(), w, cx));
            cx.notify()
        })
    });
    cx.run_until_parked();
    let pos = cx.update(|_, cx| {
        let s = view.read(cx);
        s.reading.bounds[0].get().origin
            + point(
                px(145.),
                px(s.viewport.row_y(false, 1) + s.viewport.row_height() / 2.),
            )
    });
    for (keys, expected) in [
        ("up enter", "2 │     第二行".to_owned()),
        ("up up enter", "src/文件.rs:2".into()),
        (
            "up up up enter",
            dir.path().join("src/文件.rs").display().to_string(),
        ),
        (
            "up up up up enter",
            dir.path().join("src").display().to_string(),
        ),
        ("up up up up up enter", "文件.rs".into()),
        ("up up up up up up enter", "src/文件.rs".into()),
    ] {
        cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.update(|_, cx| assert!(view.read(cx).tools.menu.is_some()));
        if keys == "up enter" {
            let menu = cx.debug_bounds("line-menu").unwrap();
            cx.simulate_click(
                point(menu.center().x, menu.bottom() - px(15.)),
                Modifiers::default(),
            );
        } else {
            cx.simulate_keystrokes(keys);
        }
        cx.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected));
    }
    cx.simulate_click(pos, Modifiers::default());
    cx.simulate_keystrokes("cmd-a");
    for (keys, expected) in [
        ("up enter", "1 │ first\n2 │     第二行\n3 │ last"),
        ("up up enter", "src/文件.rs:1-3"),
        ("up up up up up up up enter", "first\n    第二行\nlast"),
    ] {
        cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_keystrokes(keys);
        cx.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected));
    }
}

#[gpui::test]
fn settings_variable_and_constant_colors_repaint_the_same_editor(cx: &mut TestAppContext) {
    use gpui_component::{Rope, highlighter::SyntaxHighlighter};
    crate::palette::register_languages();
    let (_view, cx) = workspace(cx);
    let text = super::preferences::EDITOR_SAMPLE;
    let preview = alula_code::highlight(std::path::Path::new("preview.go"), text).unwrap();
    assert!(
        preview
            .windows(2)
            .all(|pair| pair[0].range.end <= pair[1].range.start)
    );
    let mut editor = SyntaxHighlighter::new("go");
    editor.update(None, &Rope::from(text));
    let colors = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let runs = editor.styles(&(0..text.len()), &cx.theme().highlight_theme);
            ["price", "Currency", "2"].map(|name| {
                let at = text.find(name).unwrap();
                let color = runs
                    .iter()
                    .find(|(range, _)| range.contains(&at))
                    .and_then(|(_, style)| style.color);
                let span = preview
                    .iter()
                    .find(|span| span.range.contains(&at))
                    .unwrap();
                let syntax = &cx.theme().highlight_theme.style.syntax;
                assert_eq!(color, syntax.style(span.kind).unwrap().color);
                color
            })
        })
    };
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-editor");
    let original = colors(cx);
    let mut expected = original;
    for (index, button, value) in [
        (0, "color-token-7", 0xdb1754),
        (1, "color-token-8", 0x245d91),
        (0, "color-token-7", 0x117735),
    ] {
        click(cx, button);
        click(cx, "color-hex");
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(&format!("#{value:06X}"));
        click(cx, "apply-color");
        expected[index] = Some(gpui::rgb(value).into());
        assert_eq!(colors(cx), expected);
    }
    click(cx, "settings-terminal");
    click(cx, "settings-editor");
    assert_eq!(colors(cx), expected);
    click(cx, "reset-palette");
    assert_eq!(colors(cx), original);
}

#[gpui::test]
fn token_colors_follow_active_file_and_appearance(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    std::fs::write(
        store.path(),
        r#"{"theme":"light","colors":{
            "global-light":{"variable":111,"constant":222},
            "go-light":{"variable":333},
            "global-dark":{"variable":444,"constant":555},
            "go-dark":{"constant":666}
        }}"#,
    )
    .unwrap();
    let (view, cx) = config::configured_workspace(cx, store);
    let _repo = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let check = |cx: &mut gpui::VisualTestContext, variable, constant| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let syntax = &cx.theme().highlight_theme.style.syntax;
            for (key, value) in [("variable", variable), ("constant", constant)] {
                assert_eq!(
                    syntax.style(key).unwrap().color,
                    Some(gpui::rgb(value).into())
                );
            }
        })
    };
    check(cx, 333, 222);
    for (appearance, global, scoped) in [
        ("theme-2", (444, 555), (444, 666)),
        ("theme-1", (111, 222), (333, 222)),
    ] {
        cx.simulate_keystrokes("cmd-,");
        click(cx, "settings-appearance");
        click(cx, appearance);
        click(cx, "settings-editor");
        check(cx, global.0, global.1);
        cx.simulate_keystrokes("escape");
        check(cx, scoped.0, scoped.1);
    }
}

#[gpui::test]
fn settings_palette_fills_the_preference_column(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-terminal");
    let aligned = |cx: &mut gpui::VisualTestContext, sample, family, plus| {
        cx.run_until_parked();
        let preview = cx.debug_bounds(sample).unwrap();
        let column = cx.debug_bounds("settings-column").unwrap();
        let right = cx.debug_bounds(plus).unwrap().right();
        assert!(
            (preview.center().x - column.center().x).abs() <= px(1.),
            "{sample} {preview:?} {column:?}"
        );
        for id in [sample, family, "reset-palette"] {
            let bounds = cx.debug_bounds(id).unwrap();
            assert!(
                (bounds.right() - right).abs() <= px(1.),
                "{id}: {bounds:?} right {right:?}"
            );
        }
    };
    let terminal = |cx: &mut gpui::VisualTestContext| {
        aligned(
            cx,
            "terminal-sample",
            "terminal-family",
            "terminal-size-plus",
        );
    };
    for width in [1440., 860., 1440.] {
        cx.simulate_resize(size(px(width), px(920.)));
        terminal(cx);
        let last = cx.debug_bounds("color-token-17").unwrap();
        let preview = cx.debug_bounds("terminal-sample").unwrap();
        assert!(last.left() >= preview.left() && last.right() <= preview.right());
        if width == 1440. {
            assert_eq!(preview.size.width, px(868.));
            assert_eq!(last.top(), cx.debug_bounds("color-token-9").unwrap().top());
        }
    }
    click(cx, "terminal-appearance-2");
    click(cx, "terminal-right-setting");
    cx.update(|_, cx| {
        let p = &view.read(cx).settings;
        assert_eq!(p.terminal_theme, alula_platform::Theme::Dark);
        assert!(p.terminal_right);
    });
    click(cx, "terminal-appearance-0");
    click(cx, "terminal-right-setting");
    click(cx, "color-token-17");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.settings.terminal_theme, alula_platform::Theme::System);
        assert!(!s.settings.terminal_right);
        assert_eq!(s.color_item[1], 17);
    });
    click(cx, "settings-editor");
    aligned(cx, "editor-sample", "reader-family", "code-size-plus");
    click(cx, "settings-terminal");
    for _ in 0..2 {
        cx.simulate_keystrokes("cmd-1");
        terminal(cx);
    }
    cx.simulate_resize(size(px(820.), px(510.)));
    terminal(cx);
    let pane = cx.debug_bounds("settings-content").unwrap();
    let top = cx.debug_bounds("terminal-sample").unwrap().top();
    for delta in [-800., 800.] {
        cx.simulate_event(ScrollWheelEvent {
            position: pane.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        if delta < 0. {
            let apply = cx.debug_bounds("apply-color").unwrap();
            assert!(pane.contains(&apply.center()));
            assert!(cx.debug_bounds("terminal-sample").unwrap().top() < top);
            click(cx, "palette");
            for id in ["palette-field", "palette-hue", "finish-color"] {
                let b = cx.debug_bounds(id).unwrap();
                assert!(b.top() >= px(0.) && b.bottom() <= px(510.), "{id} {b:?}");
                assert!(b.left() >= px(0.) && b.right() <= px(820.));
            }
            click(cx, "palette-field");
            click(cx, "finish-color");
            cx.update(|_, cx| assert!(view.read(cx).palette.is_none()));
        }
    }
    assert_eq!(cx.debug_bounds("terminal-sample").unwrap().top(), top);
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("终端外观");
    cx.run_until_parked();
    click(cx, "terminal-appearance-1");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).settings.terminal_theme,
            alula_platform::Theme::Light
        )
    });
    cx.simulate_keystrokes("escape");
    terminal(cx);
}

#[gpui::test]
fn choose_palette_color(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1400.), px(1200.)));
    for section in [1, 2] {
        cx.update(|_, cx| {
            view.update(cx, |s, cx| {
                s.settings_section = if section == 1 {
                    super::settings::Section::Editor
                } else {
                    super::settings::Section::Terminal
                };
                s.nav(Page::Settings, cx);
                cx.notify();
            })
        });
        cx.run_until_parked();
        let trigger = cx.debug_bounds("palette").unwrap();
        cx.simulate_click(trigger.center(), Modifiers::default());
        cx.simulate_click(
            trigger.bottom_left() + point(px(20.), px(25.)),
            Modifiers::default(),
        );
        let draft = cx.update(|_, cx| view.read(cx).color_input.read(cx).value().to_string());
        assert!(
            draft.starts_with('#') && draft.len() == 7,
            "{section}: {trigger:?} {draft}"
        );
        let apply = cx.debug_bounds("apply-color").unwrap();
        cx.simulate_click(apply.center(), Modifiers::default());
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.settings.colors.iter().any(|(scope, items)| {
                scope.starts_with(if section == 1 { "global" } else { "terminal" })
                    && items.values().any(|c| format!("#{c:06X}") == draft)
            }));
        });
    }
}

#[gpui::test]
fn scroll_both_panes(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.page = Page::Compare;
            s.content_loaded = true;
            s.selected = Some("src/example.rs".into());
            s.content = (1..=200).map(|i| format!("line {i}\n")).collect();
            s.old_text = s.content.replace("line 1\n", "old\n");
            s.set_rows(alula_code::diff(&s.old_text, &s.content));
            s.display.target = Some(alula_core::DiffTarget::Working);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let pair = |cx: &mut gpui::VisualTestContext| {
        let left = cx.debug_bounds("cell-0-13").unwrap();
        let right = cx.debug_bounds("cell-1-13").unwrap();
        assert_eq!(left.top(), right.top());
        (left, right)
    };
    let (left, _) = pair(cx);
    let scroll = |cx: &mut gpui::VisualTestContext, position, delta| {
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    };
    scroll(cx, left.center(), -90.);
    let (_, right) = pair(cx);
    assert!(right.top() < left.top() - px(5.));
    scroll(cx, right.center(), 90.);
    let (reset, _) = pair(cx);
    assert!((reset.top() - left.top()).abs() < px(1.));
}

#[cfg(target_os = "macos")]
pub(super) fn memory_sample(stage: &str, pid: u32) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
    // The V2 flavor writes exactly one rusage_info_v2 on success.
    let info = unsafe {
        assert_eq!(
            libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()),
            0
        );
        info.assume_init()
    };
    eprintln!(
        "{stage} pid={pid} footprint={} rss={}",
        info.ri_phys_footprint, info.ri_resident_size
    );
    if pid == std::process::id() {
        let mut stats = std::mem::MaybeUninit::<libc::malloc_statistics_t>::uninit();
        // SAFETY: NULL requests the sum across all malloc zones in this process.
        let stats = unsafe {
            libc::malloc_zone_statistics(std::ptr::null_mut(), stats.as_mut_ptr());
            stats.assume_init()
        };
        eprintln!(
            "heap={} allocated={}",
            stats.size_in_use, stats.size_allocated
        );
    }
}

// Run alone with ALULA_BENCH_ROOT. No persistent settings, workspace
// writes, desktop windows or user index. Only report aggregate sizes.
#[cfg(target_os = "macos")]
#[gpui::test]
fn project_memory_sample(cx: &mut TestAppContext) {
    let Some(root) = std::env::var_os("ALULA_BENCH_ROOT").map(std::path::PathBuf::from) else {
        return;
    };
    let sample = |stage: &str| memory_sample(stage, std::process::id());
    crate::palette::register_languages();
    let (view, cx) = workspace(cx);
    sample("empty");
    let repo = alula_core::Repository::open(&root).unwrap();
    let files = repo.files().unwrap();
    eprintln!("files={}", files.len());
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.root = Some(repo.root().to_owned());
            s.files = Arc::new(files);
            s.snapshot = Some(repo.snapshot().unwrap());
            s.rebuild_tree(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    sample("tree");
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sample.sqlite");
    let worker = std::env::var_os("ALULA_BENCH_INDEXER").map(std::path::PathBuf::from);
    let indexed = std::thread::spawn(move || {
        super::repository::refresh_index(
            worker.as_deref(),
            &root,
            &db,
            std::path::Path::new("git"),
            4,
            &Default::default(),
        )
        .unwrap()
    })
    .join()
    .unwrap();
    eprintln!("indexed={indexed}");
    cx.run_until_parked();
    sample("indexed");
}

// Hold a worker's wake-up to inspect the pending frame before the next poll.
// Restoring the real sender lets the test receiver close if the worker exits
// without signalling.
fn hold_worker_wake(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
    action: impl FnOnce(&mut gpui::VisualTestContext),
) -> tokio::sync::mpsc::Sender<()> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let wake = cx.update(|_, cx| view.update(cx, |s, _| std::mem::replace(&mut s.diff_ready, tx)));
    action(cx);
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |s, _| s.diff_ready = wake.clone()));
    assert_eq!(rx.blocking_recv(), Some(()));
    wake
}

pub(super) fn poll_until(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
    ready: impl Fn(&Workspace) -> bool,
) {
    // A real server can spend most of its first query importing a project.
    let timeout = cx.update(|_, cx| {
        let s = &view.read(cx).settings;
        if s.lsp_enabled {
            u64::from(s.lsp_timeout) + 3
        } else {
            8
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout.max(8));
    loop {
        cx.run_until_parked();
        if cx.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.poll(w, cx);
                assert!(std::time::Instant::now() < deadline, "{}", s.status);
                ready(s)
            })
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(6));
    }
    cx.run_until_parked();
}
// GPUI recycles historical selectors. Measure current toolbar geometry.
fn toolbar_gap(cx: &mut gpui::VisualTestContext) -> gpui::Pixels {
    cx.debug_bounds("search-project").unwrap().left()
        - cx.debug_bounds("branch-picker").unwrap().right()
}
pub(super) fn click(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let p = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} missing"))
        .center();
    cx.simulate_click(p, Modifiers::default());
}
fn toggle_source_blame(cx: &mut gpui::VisualTestContext) {
    let gutter = cx.debug_bounds("source-gutter").unwrap();
    let at = gutter.origin + point(px(6.), px(15.));
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    click(cx, "menu-blame");
    cx.run_until_parked();
}
fn has_dialog(win: &mut gpui::VisualTestContext) -> bool {
    assert!(!win.has_pending_prompt(), "unexpected platform prompt");
    win.update(|w, cx| super::prompt::active(w, cx).is_some())
}

pub(super) fn answer_dialog(win: &mut gpui::VisualTestContext, label: &str) {
    win.run_until_parked();
    let i = win.update(|w, cx| {
        let dialog = super::prompt::active(w, cx).expect("expected an in-app confirmation");
        dialog
            .read(cx)
            .choices
            .iter()
            .position(|c| c.label().as_ref() == label)
            .unwrap_or_else(|| panic!("missing {label} in {}", dialog.read(cx).title))
    });
    click(
        win,
        ["prompt-choice-0", "prompt-choice-1", "prompt-choice-2"][i],
    );
    win.run_until_parked();
    assert!(!has_dialog(win));
}

#[gpui::test]
fn prompt_scroll_and_keyboard_keep_choices_visible(cx: &mut TestAppContext) {
    let (_, win) = workspace(cx);
    let details = (0..100)
        .map(|i| format!("src/folder_{i}/module.rs"))
        .collect::<Vec<_>>()
        .join("\n");
    for (width, height) in [(1000., 640.), (410., 350.)] {
        win.simulate_resize(size(px(width), px(height)));
        let answer = win.update(|w, cx| {
            super::prompt::ask(
                w,
                gpui::PromptLevel::Critical,
                "关闭前保存修改？",
                Some(&details),
                &["取消", "保存", "放弃修改"],
                cx,
            )
        });
        win.run_until_parked();
        let card = win.debug_bounds("prompt-card").unwrap();
        assert!(
            card.left() >= px(0.)
                && card.right() <= px(width)
                && card.top() >= px(0.)
                && card.bottom() <= px(height),
            "{card:?}"
        );
        let save = win.debug_bounds("prompt-choice-1").unwrap();
        assert_eq!(save.size.height, px(22.));
        let text = win.debug_bounds("prompt-detail").unwrap();
        let body = win.debug_bounds("prompt-body").unwrap();
        assert!(body.bottom() < save.top() && save.bottom() < card.bottom());
        win.simulate_event(ScrollWheelEvent {
            position: body.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-125.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        assert!(win.debug_bounds("prompt-detail").unwrap().top() < text.top());
        assert_eq!(win.debug_bounds("prompt-choice-1").unwrap(), save);
        win.simulate_keystrokes("right enter");
        win.run_until_parked();
        assert_eq!(win.background_executor.block(answer), Ok(1));
        assert!(!has_dialog(win));
    }
}

fn named_file(cx: &mut gpui::VisualTestContext) {
    let point = cx.debug_bounds("new-file").unwrap().center();
    cx.simulate_click(
        point,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
}
#[gpui::test]
fn new_file_and_markup(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("guide.md"), "# Guide\n\n**bold**\n\n- item\n").unwrap();
    let (view, cx) = workspace(cx);
    let repo = alula_core::Repository::open(&root).unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.root = Some(root.clone());
            s.files = Arc::new(repo.files().unwrap());
            s.snapshot = Some(repo.snapshot().unwrap());
            s.rebuild_tree(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.rendered.is_some());
    assert!(cx.debug_bounds("markdown").unwrap().size.width > px(250.));
    click(cx, "markdown-toggle");
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().starts_with("# Guide")));
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("cmd-s");
    assert!(cx.debug_bounds("markdown").is_some());
    cx.update(|w, cx| view.update(cx, |s, cx| s.show_overlay(Overlay::Search, w, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("project-query").is_some());
    cx.simulate_input("guide.md");
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    assert!(cx.debug_bounds("search-markdown").unwrap().size.width > px(200.));
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.rendered.is_some()
    });
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).selected.as_deref(),
            Some(std::path::Path::new("guide.md"))
        )
    });
    named_file(cx);
    cx.simulate_input("guide.md");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert!(view.read(cx).tools.creation_error.is_some()));
    assert!(
        std::fs::read_to_string(root.join("guide.md"))
            .unwrap()
            .starts_with("# Guide")
    );
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("sample.rs");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.tools.editing && !s.busy);
    cx.simulate_input("sample");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "sample"));
    assert_eq!(std::fs::metadata(root.join("sample.rs")).unwrap().len(), 0);
    cx.simulate_keystrokes("cmd-s");
    assert!(toolbar_gap(cx) < px(20.));
    poll_until(&view, cx, |s| s.content == "sample" && !s.busy);
    assert!(toolbar_gap(cx) < px(20.));
    assert_eq!(
        std::fs::read_to_string(root.join("sample.rs")).unwrap(),
        "sample"
    );
    cx.update(|w, cx| view.update(cx, |s, cx| s.show_overlay(Overlay::Search, w, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("guide.md:3");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded && s.content.starts_with("# Guide")
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.rendered.is_none());
        assert_eq!(s.reader.read(cx).cursor_position().line, 2);
    });
}

#[cfg(target_os = "macos")]
fn sample_pdf() -> Vec<u8> {
    use std::fmt::Write;
    let mut text = String::from("%PDF-1.4\n");
    let mut offsets = vec![];
    for object in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Resources << >> >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources << >> >>",
    ] {
        offsets.push(text.len());
        writeln!(text, "{} 0 obj\n{object}\nendobj", offsets.len()).unwrap();
    }
    let start = text.len();
    text.push_str("xref\n0 5\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(text, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        text,
        "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    text.into_bytes()
}
#[cfg(target_os = "macos")]
#[gpui::test]
fn pdf_and_image_tabs(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("a.pdf"), sample_pdf()).unwrap();
    image::RgbaImage::from_pixel(24, 16, image::Rgba([255, 0, 0, 255]))
        .save(root.join("b.png"))
        .unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.root = Some(root);
            s.files = Arc::new(vec!["a.pdf".into(), "b.png".into()]);
            s.rebuild_tree(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.picture.is_some());
    assert!(cx.debug_bounds("picture").unwrap().size.height > px(100.));
    click(cx, "next-page");
    poll_until(&view, cx, |s| {
        s.picture.as_ref().is_some_and(|p| p.page == 2)
    });
    cx.update(|_, cx| {
        let size = view.read(cx).picture.as_ref().unwrap().image.size(0);
        assert!(size.width > size.height);
    });
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.picture.as_ref().is_some_and(|p| p.pages == 1)
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.can_edit_source());
        assert_eq!(
            &s.picture.as_ref().unwrap().image.as_bytes(0).unwrap()[..4],
            &[0, 0, 255, 255]
        );
    });
}

#[gpui::test]
fn scroll_reader_with_authors(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = tempfile::tempdir().unwrap();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.root = Some(dir.path().into());
            s.selected = Some("example.rs".into());
            s.content_loaded = true;
            s.content = (1..=180)
                .map(|i| format!("line {i}"))
                .collect::<Vec<_>>()
                .join("\n");
            s.reader.update(cx, |i, cx| {
                i.set_line_number(false, w, cx);
                i.set_value(s.content.clone(), w, cx)
            });
            let rows = (1..=180)
                .map(|line| alula_core::BlameLine {
                    line,
                    original_line: line,
                    author: format!("author{line}"),
                    id: format!("{line:040x}"),
                    date: "1760000000".into(),
                    ..Default::default()
                })
                .collect();
            s.annotations = Some(Arc::new(super::gutter::AttributionRows::new(rows)));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let gutter = cx.debug_bounds("source-gutter").unwrap();
    let (rect, h) = cx.update(|_, cx| {
        let s = view.read(cx);
        (s.reading.bounds[0].get(), s.viewport.row_height())
    });
    assert_eq!(rect.top(), gutter.top());
    assert!(h > 8.);
    let inner = f32::from(rect.size.height) - 16.;
    let bottom = 180. * h - inner;
    let mut offset = 0f32;
    for delta in [-37.5, 16.25, -32.25, -9999., 14.75, 9999.] {
        cx.simulate_event(ScrollWheelEvent {
            position: rect.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        offset = (offset - delta).clamp(0., bottom);
        let row = (offset / h).ceil() as usize + 2;
        let y = cx.update(|_, cx| view.read(cx).viewport.row_y(false, row));
        assert!(
            (y - (8. + row as f32 * h - offset)).abs() < 0.5,
            "{row} {y} {delta} {h} {offset}"
        );
        let pos = gutter.origin + point(px(35.), px(y + h / 2.));
        cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_keystrokes("up enter");
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                format!("{0} │ line {0}", row + 1)
            )
        });
    }
}

fn test_repo(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        root.join("a.go"),
        "package demo\nfunc run() { a, err := makeReport(42) }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("b.go"),
        "package demo\nfunc makeReport(n int) (int,error) { return n,nil }\n",
    )
    .unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(view, cx, |s| s.snapshot.is_some() && !s.busy);
    tmp
}

#[gpui::test]
fn cached_results_restore_selection_and_refresh_quietly(cx: &mut TestAppContext) {
    use std::time::Duration;
    let (view, cx) = workspace(cx);
    let temp = test_repo(&view, cx);
    let open = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| view.update(cx, |s, cx| s.show_overlay(Overlay::Search, w, cx)));
        cx.run_until_parked();
    };
    open(cx);
    cx.simulate_input("makeReport");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(180));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    let title = cx.debug_bounds("result-title-0").unwrap();
    let path = cx.debug_bounds("result-location-0").unwrap();
    assert!(title.top() < path.top());
    cx.simulate_keystrokes("down");
    poll_until(&view, cx, |s| {
        s.reading.hit == 1 && s.reading.preview.is_some()
    });
    let hits = cx.update(|_, cx| view.read(cx).search_hits.clone());
    cx.simulate_keystrokes("escape");
    open(cx);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.lookup.loading && Arc::ptr_eq(&hits, &s.search_hits));
        assert_eq!(s.reading.hit, 1);
    });
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.simulate_keystrokes("escape");
    // An external edit between closing and reopening a cached search
    // must invalidate the selected line even before the next Git poll.
    std::fs::write(temp.path().join("b.go"), "package demo\n// renamed").unwrap();
    open(cx);
    poll_until(&view, cx, |s| {
        s.search_hits.len() == 1 && s.reading.preview.is_some()
    });
    cx.update(|_, cx| assert!(view.read(cx).search_hits[0].path.ends_with("a.go")));
    cx.simulate_keystrokes("escape");
    std::fs::write(temp.path().join("c.go"), "package demo\n// makeReport").unwrap();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.status = "keep".into();
            s.last_refresh = std::time::Instant::now() - Duration::from_secs(13);
            s.poll(w, cx);
            assert!(!s.busy && s.automatic_refresh.is_some());
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(toolbar_gap(cx) < px(20.), "{:?}", toolbar_gap(cx));
    poll_until(&view, cx, |s| s.automatic_refresh.is_none());
    cx.update(|_, cx| assert_eq!(view.read(cx).status, "keep"));
    open(cx);
    poll_until(&view, cx, |s| s.search_hits.len() == 2);
    cx.simulate_keystrokes("escape");
    click(cx, "refresh");
    cx.run_until_parked();
    assert!(toolbar_gap(cx) > px(50.));
    click(cx, "cancel-task");
    cx.update(|_, cx| assert!(view.read(cx).operation_cancel.is_cancelled()));
    poll_until(&view, cx, |s| !s.busy);
}
#[cfg(target_os = "macos")]
#[gpui::test]
fn record_force_and_jump_in_reader_and_preview(cx: &mut TestAppContext) {
    use gpui::{EntityInputHandler, MouseButton};
    let (view, cx) = workspace(cx);
    let _temp = test_repo(&view, cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings_section = super::settings::Section::Keys;
            s.nav(Page::Settings, cx);
        })
    });
    cx.run_until_parked();
    click(cx, "secondary-implementation");
    assert!(cx.debug_bounds("force-click").is_none());
    let record = cx.debug_bounds("shortcut-recorder").unwrap().center();
    cx.simulate_mouse_down(record, MouseButton::Left, Modifiers::default());
    super::reading::DEEP_PRESS.with(|v| v.set(true));
    cx.simulate_mouse_up(record, MouseButton::Left, Modifiers::default());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).pending_shortcut.as_deref(),
            Some("force-click")
        )
    });
    click(cx, "save-shortcut");
    cx.update(|_, cx| view.update(cx, |s, cx| s.nav(Page::Code, cx)));
    cx.run_until_parked();
    let position = |preview: bool, cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[usize::from(preview)].get();
            let input = if preview { &s.preview } else { &s.reader }.clone();
            let i = input.read(cx).value().find("makeReport").unwrap() + 5;
            let b = input
                .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                .unwrap();
            b.center() + point(px(0.), px(8.))
        })
    };
    for (mods, force) in [
        (
            Modifiers {
                alt: true,
                platform: true,
                ..Default::default()
            },
            false,
        ),
        (Modifiers::default(), true),
    ] {
        click(cx, "file-0");
        poll_until(&view, cx, |s| s.content.contains("func run"));
        let p = position(false, cx);
        cx.simulate_mouse_down(p, MouseButton::Left, mods);
        if force {
            super::reading::DEEP_PRESS.with(|v| v.set(true));
        }
        cx.simulate_mouse_up(p, MouseButton::Left, mods);
        poll_until(&view, cx, |s| s.content.contains("func makeReport"));
        cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 1));
    }
    cx.update(|w, cx| view.update(cx, |s, cx| s.show_overlay(Overlay::Search, w, cx)));
    cx.run_until_parked();
    cx.simulate_input("a.go");
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    let p = position(true, cx);
    cx.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
    super::reading::DEEP_PRESS.with(|v| v.set(true));
    cx.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
    poll_until(&view, cx, |s| {
        s.reading
            .preview
            .as_ref()
            .is_some_and(|t| t.source.path().ends_with("b.go"))
    });
}

#[gpui::test]
fn sidebar_segments_keep_width_on_bookmarks(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    for width in [300., 480., 230.] {
        click(cx, "sidebar-toggle");
        cx.update(|_, cx| view.update(cx, |s, _| s.settings.sidebar_width = width));
        click(cx, "sidebar-toggle");
        cx.run_until_parked();
        let pane = cx.debug_bounds("sidebar-pane").unwrap();
        assert_eq!(pane.size.width, px(width - 6.));
        let bounds = |cx: &mut gpui::VisualTestContext| {
            ["code", "bookmarks", "git"].map(|id| cx.debug_bounds(id).unwrap())
        };
        let before = bounds(cx);
        let track = cx.debug_bounds("sidebar-track").unwrap();
        let verify = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            assert_eq!(cx.debug_bounds("sidebar-pane").unwrap(), pane);
            assert_eq!(cx.debug_bounds("sidebar-track").unwrap(), track);
            assert_eq!(bounds(cx), before);
            assert_eq!(cx.debug_bounds("sidebar-indicator"), cx.debug_bounds(id));
            assert_eq!(track.left() - pane.left(), px(10.));
            assert_eq!(pane.right() - track.right(), px(10.));
            assert_eq!(before[0].left() - track.left(), px(2.));
            assert_eq!(track.right() - before[2].right(), px(2.));
            assert_eq!(before[0].right(), before[1].left());
            assert_eq!(before[1].right(), before[2].left());
            for button in before {
                assert!((button.size.width - (track.size.width - px(4.)) / 3.).abs() <= px(1.));
            }
        };
        verify(cx, "code");
        for id in ["bookmarks", "git", "bookmarks", "code"] {
            click(cx, id);
            cx.run_until_parked();
            verify(cx, id);
        }
        poll_until(&view, cx, |s| s.page == Page::Code && s.content_loaded);
        cx.simulate_keystrokes("alt-f3 cmd-f3");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.reading.bookmarks);
            assert_eq!(s.settings.bookmarks.len(), 1);
        });
        verify(cx, "bookmarks");
        cx.simulate_mouse_move(before[2].center(), None, Modifiers::default());
        cx.simulate_click(
            point(track.center().x, track.bottom() + px(100.)),
            Modifiers::default(),
        );
        verify(cx, "bookmarks");
        cx.simulate_click(
            point(before[0].right() - px(1.), track.center().y),
            Modifiers::default(),
        );
        verify(cx, "code");
        cx.simulate_keystrokes("alt-f3");
        cx.update(|_, cx| assert!(view.read(cx).settings.bookmarks.is_empty()));
    }
}

#[gpui::test]
fn sidebar_slide_and_file_tab_shadow(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    let shadow = |cx: &mut gpui::VisualTestContext| {
        let strip = cx.debug_bounds("file-tabs").unwrap();
        let edge = cx.debug_bounds("file-tabs-shadow").unwrap();
        let reader = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
        assert_eq!(strip.bottom(), edge.top());
        assert_eq!(
            cx.debug_bounds("file-tabs-row").unwrap().size.width,
            edge.size.width
        );
        assert!(edge.size.height > px(0.) && edge.size.height <= px(3.));
        assert!(edge.bottom() <= reader.top());
    };
    shadow(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.wrap_tabs = !s.settings.wrap_tabs;
            s.settings.reduced_motion = false;
            cx.notify();
        })
    });
    cx.run_until_parked();
    shadow(cx);
    let step = |cx: &mut gpui::VisualTestContext, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        cx.debug_bounds("sidebar-indicator").unwrap().center().x
    };
    let files = cx.debug_bounds("code").unwrap().center().x;
    let bookmarks = cx.debug_bounds("bookmarks").unwrap().center().x;
    let git = cx.debug_bounds("git").unwrap().center().x;
    let near = |x: gpui::Pixels, y: gpui::Pixels| assert!((x - y).abs() <= px(1.), "{x:?} {y:?}");
    near(step(cx, 0), files);
    click(cx, "bookmarks");
    cx.update(|_, cx| assert!(view.read(cx).reading.bookmarks));
    let mid = step(cx, 80);
    if !alula_platform::prefers_reduced_motion() {
        assert!(
            files < mid && mid < bookmarks,
            "{files:?} {mid:?} {bookmarks:?}"
        );
        click(cx, "code");
        near(step(cx, 0), mid);
        let reverse = step(cx, 80);
        assert!(files < reverse && reverse < mid);
        click(cx, "git");
        near(step(cx, 0), reverse);
        let moving = step(cx, 80);
        assert!(reverse < moving && moving < git);
    } else {
        click(cx, "git");
    }
    near(step(cx, 200), git);
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Changes));
    click(cx, "git");
    near(step(cx, 40), git);
    click(cx, "bookmarks");
    near(step(cx, 200), bookmarks);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            cx.notify();
        })
    });
    click(cx, "code");
    near(step(cx, 0), files);
    poll_until(&view, cx, |s| s.content.contains("func run"));
    click(cx, "sidebar-toggle");
    click(cx, "sidebar-toggle");
    near(step(cx, 0), cx.debug_bounds("code").unwrap().center().x);
    shadow(cx);
}

#[gpui::test]
fn file_tab_overflow_reveals_selection_without_moving_reader(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    cx.simulate_resize(size(px(1050.), px(690.)));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let top = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().top());
    let files: Vec<_> = (0..8)
        .map(|i| {
            let path = tmp
                .path()
                .join(format!("service-{i}/src/long-configuration-parser.go"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("// file {i}")).unwrap();
            path
        })
        .collect();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert!(!s.settings.wrap_tabs);
            s.open_paths(&files, w, cx);
        })
    });
    poll_until(&view, cx, |s| s.content_loaded && s.content == "// file 7");
    let check = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let strip = cx.debug_bounds("file-tabs").unwrap();
        let tab = cx.debug_bounds(id).unwrap();
        let list = cx.debug_bounds("open-file-list").unwrap();
        assert!(
            tab.left() >= strip.left() && tab.right() <= strip.right(),
            "{tab:?} in {strip:?}"
        );
        assert!(strip.right() <= list.left() && strip.size.height <= px(40.));
        assert_eq!(
            cx.debug_bounds("file-tabs-shadow").unwrap().top(),
            strip.bottom()
        );
        cx.update(|_, cx| assert_eq!(view.read(cx).reading.bounds[0].get().top(), top));
        strip
    };
    let strip = check(cx, "tab-container-8");
    assert!(
        cx.debug_bounds("tab-title-8-service-7/src/long-configuration-parser.go")
            .is_some()
    );
    cx.simulate_resize(size(px(900.), px(690.)));
    cx.run_until_parked();
    let small = check(cx, "tab-container-8");
    assert!(small.size.width < strip.size.width);
    let offset = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).file_tabs_scroll.offset().x)
    };
    let initial = offset(cx);
    assert!(initial < px(-100.));
    for (dx, dy) in [(0., 100.), (-100., 0.)] {
        cx.simulate_event(ScrollWheelEvent {
            position: small.center(),
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(offset(cx), initial + px(dy));
    }
    cx.simulate_event(ScrollWheelEvent {
        position: small.center(),
        delta: ScrollDelta::Lines(point(0., 1000.)),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(offset(cx), px(0.));
    click(cx, "open-file-list");
    click(cx, "file-list-item-8");
    cx.run_until_parked();
    check(cx, "tab-container-8");
    click(cx, "open-file-list");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    check(cx, "tab-container-8");
    click(cx, "open-file-list");
    click(cx, "file-list-item-1");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "// file 0");
    check(cx, "tab-container-1");
    click(cx, "open-file-list");
    click(cx, "file-list-item-8");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "// file 7");
    check(cx, "tab-container-8");
    click(cx, "close-tab-8");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.reading.tabs.paths().len() == 8
    });
    check(cx, "tab-container-7");
}

#[gpui::test]
fn bookmark_title_keeps_filename_and_line_above_directory_and_source(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let path = tmp
        .path()
        .join("service/nested/api/controllers/AlertController.php");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "function alert() {}\n").unwrap();
    cx.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[path], w, cx)));
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("alt-f3 cmd-f3");
    poll_until(&view, cx, |s| {
        s.bookmark_previews
            .as_ref()
            .is_some_and(|p| p.lines == ["function alert() {}"])
    });
    let name = cx
        .debug_bounds("bookmark-name-0-AlertController.php")
        .unwrap();
    let line = cx.debug_bounds("bookmark-line-0-1").unwrap();
    let folder = cx.debug_bounds("bookmark-folder-0").unwrap();
    let code = cx.debug_bounds("bookmark-preview-0").unwrap();
    assert!(name.size.width > px(60.) && line.size.width > px(5.));
    assert!(name.right() <= line.left() && line.right() <= folder.right() + px(1.));
    assert!(line.bottom() <= folder.top() && folder.bottom() <= code.top());
    let no_note = cx.debug_bounds("bookmark-row-0").unwrap();
    click(cx, "bookmark-edit-0");
    let note = format!(
        "{}\n{}\n{}",
        "待核对这个条件 ".repeat(12),
        "a".repeat(200),
        "末行备注"
    );
    cx.simulate_input(&note);
    click(cx, "submit-dialog");
    poll_until(&view, cx, |s| {
        s.dialog == Dialog::None
            && s.bookmark_previews
                .as_ref()
                .is_some_and(|p| !p.lines.is_empty())
    });
    let row = cx.debug_bounds("bookmark-row-0").unwrap();
    let body = cx.debug_bounds("bookmark-note-0").unwrap();
    assert!((px(24.)..=px(32.)).contains(&body.size.height), "{body:?}");
    assert!(
        row.size.height <= px(92.) && no_note.size.height <= px(60.),
        "{row:?} {no_note:?}"
    );
    assert!(body.bottom() <= row.bottom());
    assert!(body.right() <= cx.debug_bounds("bookmark-edit-0").unwrap().left());
    cx.simulate_mouse_move(body.center(), None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(850));
    cx.run_until_parked();
    assert!(cx.debug_bounds("bookmark-tip-0").is_some());
    click(cx, "bookmark-edit-0");
    cx.update(|_, cx| assert_eq!(view.read(cx).form.read(cx).value().as_str(), note));
    cx.simulate_keystrokes("escape");
    click(cx, "code");
    click(cx, "file-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    click(cx, "bookmarks");
    assert_eq!(
        cx.debug_bounds("bookmark-row-0").unwrap().size.height,
        row.size.height
    );
    click(cx, "bookmark-folder-0");
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.selected.as_deref()
                == Some(std::path::Path::new(
                    "service/nested/api/controllers/AlertController.php",
                ))
    });
    click(cx, "bookmark-remove-0");
    cx.update(|_, cx| assert!(view.read(cx).settings.bookmarks.is_empty()));
}

#[gpui::test]
fn tab_shadow_tracks_wrapping_and_scrolling(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    for i in 0..5 {
        std::fs::write(
            tmp.path()
                .join(format!("long-source-configuration-parser-{i}.go")),
            format!("// file {i}"),
        )
        .unwrap();
    }
    cx.simulate_resize(size(px(980.), px(670.)));
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.preview_on_click = false;
            s.settings.wrap_tabs = true;
        })
    });
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 7);
    for (i, id) in ["file-2", "file-3", "file-4", "file-5", "file-6"]
        .into_iter()
        .enumerate()
    {
        click(cx, id);
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content == format!("// file {i}")
        });
    }
    let strip = cx.debug_bounds("file-tabs").unwrap();
    let edge = cx.debug_bounds("file-tabs-shadow").unwrap();
    assert_eq!(strip.bottom(), edge.top());
    assert!(strip.size.height > px(64.));
    let scroll = |cx: &mut gpui::VisualTestContext, dy| {
        cx.simulate_event(ScrollWheelEvent {
            position: strip.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.debug_bounds("tab-container-2").unwrap().top()
    };
    let top = scroll(cx, 200.);
    assert!(scroll(cx, -90.) < top);
    assert_eq!(scroll(cx, 90.), top);
    assert_eq!(cx.debug_bounds("file-tabs-shadow").unwrap(), edge);
    for _ in 0..3 {
        scroll(cx, 200.);
        click(cx, "close-tab-0");
    }
    let edge_after = cx.debug_bounds("file-tabs-shadow").unwrap();
    assert!(edge_after.top() < edge.top());
    assert_eq!(
        edge_after.top(),
        cx.debug_bounds("file-tabs").unwrap().bottom()
    );
    cx.update(|_, cx| assert_eq!(view.read(cx).content, "// file 4"));
}

#[gpui::test]
fn footer_picker_and_compact_targets(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    let reader = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    assert!(reader.top() - cx.debug_bounds("tab-container-0").unwrap().bottom() < px(14.));
    assert!(cx.debug_bounds("crumb-1").unwrap().top() >= reader.bottom());
    assert!(cx.debug_bounds("blame").is_none());
    assert!(cx.debug_bounds("expand-reader").unwrap().top() >= reader.bottom());
    click(cx, "crumb-0");
    cx.simulate_keystrokes("escape");
    click(cx, "crumb-1");
    click(cx, "path-entry-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            let source = s.reading.sources.get(s.selected.as_ref().unwrap()).unwrap();
            let targets = super::navigation::outline(
                source,
                "package demo\nfunc alpha() {}\nfunc beta() {}\n".into(),
                &Default::default(),
            );
            s.navigation_result(targets, false, w, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let file = cx.debug_bounds("candidate-file-0").unwrap();
    let role = cx.debug_bounds("candidate-role-0").unwrap();
    assert!(
        file.size.width < px(75.) && role.left() - file.right() <= px(10.),
        "{file:?} {role:?}"
    );
    cx.simulate_keystrokes("down escape");
    cx.update(|_, cx| assert!(view.read(cx).reading.candidates.is_none()));
}

#[gpui::test]
fn inline_commit_follows_caret_and_previews_history(cx: &mut TestAppContext) {
    use gpui::{EntityInputHandler, MouseButton};
    use gpui_component::RopeExt;
    let (view, cx) = workspace(cx);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(args)
                .status()
                .unwrap()
                .success()
        )
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Local author"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    let code = format!(
        "package demo\n\t// 测试 😀\n// {}\n{}",
        "long".repeat(90),
        "// next\n".repeat(80)
    );
    std::fs::write(root.join("a.go"), &code).unwrap();
    let repo = alula_core::Repository::open(&root).unwrap();
    repo.stage(std::path::Path::new("a.go")).unwrap();
    repo.commit("inline test").unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let (rect, h) = cx.update(|_, cx| {
        let s = view.read(cx);
        (s.reading.bounds[0].get(), s.viewport.row_height())
    });
    let select = |row: usize, cx: &mut gpui::VisualTestContext| {
        let p = rect.origin + point(px(80.), px(8. + (row as f32 + 0.5) * h));
        cx.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    };
    select(1, cx);
    poll_until(&view, cx, |s| s.viewport.note.get().is_some());
    cx.update(|w, cx| {
        let s = view.read(cx);
        let note = s.viewport.note.get().unwrap();
        assert_eq!(note.top(), rect.top() + px(8. + h));
        let reader = s.reader.clone();
        let end = reader.update(cx, |r, cx| {
            let offset = r.text().byte_to_utf16_idx(r.text().line_end_offset(1));
            r.bounds_for_range(offset..offset, rect, w, cx)
                .unwrap()
                .left()
        });
        assert!(note.left() > end && note.left() - end < px(32.));
        assert_eq!(reader.read(cx).value().as_str(), code);
    });
    select(2, cx);
    cx.update(|_, cx| assert!(view.read(cx).viewport.note.get().is_none()));
    poll_until(&view, cx, |s| s.viewport.note.get().is_some());
    let wheel = |x, y, cx: &mut gpui::VisualTestContext| {
        cx.simulate_event(ScrollWheelEvent {
            position: rect.center(),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
    };
    let note = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).viewport.note.get().unwrap())
    };
    assert!(note(cx).left() > rect.right());
    wheel(-9999., 0., cx);
    let after = note(cx);
    assert!(rect.contains(&after.center()));
    wheel(0., -12.5, cx);
    assert_eq!(note(cx).top(), after.top() - px(12.5));
    wheel(0., -200., cx);
    cx.update(|_, cx| assert!(view.read(cx).viewport.note.get().is_none()));
    wheel(0., 212.5, cx);
    assert_eq!(note(cx), after);
    let target = note(cx).center();
    let area = cx
        .debug_bounds("inline-author")
        .expect("visible inline author");
    assert!(area.contains(&target), "{area:?} {target:?}");
    cx.simulate_mouse_move(target, None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(850));
    cx.run_until_parked();
    assert!(cx.debug_bounds("inline-commit-tip").is_some());
    cx.simulate_mouse_down(target, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(target, gpui::MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("menu-blame-commit").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_click(target, Modifiers::default());
    poll_until(&view, cx, |s| {
        s.tools.review.as_ref().and_then(|r| r.compared()).is_some()
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code && s.history_anchor.is_none());
        let commit = s.tools.review.as_ref().unwrap().selected_commit();
        assert_eq!(commit.author, "Local author");
        assert_eq!(commit.subject, "inline test");
        let rows = s.tools.review.as_ref().unwrap().compared().unwrap();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[2].new.as_ref().unwrap().number, 3);
        assert_eq!(rows[1].new.as_ref().unwrap().text, "\t// 测试 😀");
        assert!(rows.iter().all(|r| r.old.is_none()));
        assert_eq!(
            rows.iter()
                .filter(|r| r.kind != alula_code::DiffKind::Equal)
                .count(),
            1
        );
    });
    assert!(cx.debug_bounds("line-commit-0").is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!(note(cx), after);
}

#[gpui::test]
fn breadcrumbs_browse_folders_and_protect_edits(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    let dir = tmp.path().join("dir/sub");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("data.go"), "package nested\n").unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| s.files.len() == 3 && !s.busy);
    click(cx, "crumb-0");
    click(cx, "path-entry-0"); // dir
    click(cx, "path-entry-1"); // sub
    click(cx, "path-entry-0"); // ..
    click(cx, "path-entry-1");
    click(cx, "path-entry-1"); // data.go
    poll_until(&view, cx, |s| s.content.contains("package nested"));
    let leaf = cx.debug_bounds("crumb-3").unwrap();
    assert!(leaf.left() > cx.debug_bounds("crumb-2").unwrap().right());
    click(cx, "source-lock");
    cx.simulate_input("// draft");
    click(cx, "crumb-0");
    click(cx, "path-entry-1");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    click(cx, "tab-container-1");
    poll_until(&view, cx, |s| s.tools.modified);
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .starts_with("// draft")
        )
    });
    click(cx, "crumb-0");
    click(cx, "path-entry-2");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
}

#[gpui::test]
fn draft_survives_git_and_close_choices(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let file = tmp.path().join("a.go");
    let original = std::fs::read_to_string(&file).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("// draft");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert!(!view.read(cx).tools.modified));
    cx.simulate_keystrokes("shift-cmd-z");
    cx.run_until_parked();
    assert!(cx.debug_bounds("dirty-tab-0").is_some());
    cx.update(|_, cx| assert!(!view.read(cx).status.contains("保存")));
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    cx.update(|_, cx| assert!(!view.read(cx).content.contains("// draft")));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(!cx.simulate_close());
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    click(cx, "read-change-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    click(cx, "code");
    poll_until(&view, cx, |s| s.tools.modified);
    cx.update(|_, cx| {
        let r = view.read(cx).reader.read(cx);
        assert!(r.value().starts_with("// draft"));
        assert_eq!(r.cursor(), 8);
    });
    click(cx, "close-tab-0");
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    assert!(cx.debug_bounds("dirty-tab-0").is_some());
    click(cx, "close-tab-0");
    answer_dialog(cx, "放弃修改");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content == original);
    click(cx, "source-lock");
    cx.simulate_input("// saved");
    cx.simulate_keystrokes("cmd-w");
    assert!(has_dialog(cx));
    answer_dialog(cx, "保存");
    poll_until(&view, cx, |s| !s.busy && s.selected.is_none());
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .starts_with("// saved")
    );
    assert!(toolbar_gap(cx) < px(20.));
}

#[gpui::test]
fn draft_close_checks_external_changes(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("draft");
    click(cx, "git");
    let file = tmp.path().join("a.go");
    std::fs::write(&file, "external").unwrap();
    click(cx, "code");
    poll_until(&view, cx, |s| s.tools.modified);
    click(cx, "close-tab-0");
    answer_dialog(cx, "保存");
    poll_until(&view, cx, |s| s.status.contains("保存失败"));
    assert_eq!(std::fs::read_to_string(file).unwrap(), "external");
    assert!(cx.debug_bounds("dirty-tab-0").is_some());
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().starts_with("draft")));
}

#[gpui::test]
fn markdown_preferences_and_snapshots(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let path = tmp.path().join("notes.MD");
    std::fs::write(&path, "# Before\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(tmp.path())
            .args(["add", "notes.MD"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(&path, "# After\n\n- bullet\n\n**bold**\n").unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    super::live_markdown::HEADING.set(None);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    assert_eq!(
        super::live_markdown::HEADING.get().unwrap().0,
        px(16. * 1.50)
    );
    assert_eq!(
        cx.debug_bounds("markdown-column").unwrap().size.width,
        px(800.)
    );
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-markdown");
    click(cx, "markdown-numbered");
    click(cx, "markdown-width-2");
    click(cx, "markdown-size-plus");
    click(cx, "markdown-size-plus");
    click(cx, "settings-files");
    click(cx, "preview-on-click");
    click(cx, "double-click-close");
    click(cx, "tree-auto-reveal");
    click(cx, "full-tab-names");
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("markdown-column").unwrap().size.width > px(900.));
    cx.update(|_, cx| {
        let settings = &view.read(cx).settings;
        assert_eq!(settings.markdown_size, 18);
        assert!(
            view.read(cx)
                .rendered
                .as_ref()
                .unwrap()
                .contains("1　After")
        );
        assert!(!settings.preview_on_click);
        assert!(
            settings.full_tab_names
                && settings.close_tab_on_double_click
                && !settings.tree_auto_reveal
        );
    });
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.starts_with("# After")
    });
    click(cx, "snapshot-new");
    cx.update(|_, cx| assert!(view.read(cx).rendered.as_ref().unwrap().contains("After")));
    click(cx, "swap-snapshot");
    cx.update(|_, cx| assert!(view.read(cx).rendered.as_ref().unwrap().contains("Before")));
    click(cx, "markdown-toggle");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "# Before\n"));
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).rendered.is_none()));
    click(cx, "code");
    poll_until(&view, cx, |s| s.rendered.is_some());
    click(cx, "markdown-toggle");
    click(cx, "git");
    poll_until(&view, cx, |s| s.content_loaded && s.page == Page::Changes);
    click(cx, "code");
    poll_until(&view, cx, |s| s.content_loaded && s.page == Page::Code);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.rendered.is_none());
        assert_eq!(
            s.reading.tabs.saved(s.selected.as_deref())[0].markdown_preview,
            Some(false)
        );
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    cx.update(|_, cx| assert_eq!(view.read(cx).reading.tabs.paths().len(), 3));
    let position = cx.debug_bounds("tab-container-2").unwrap().center();
    cx.simulate_click(position, Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    poll_until(&view, cx, |s| {
        s.reading.tabs.paths().len() == 2 && s.content_loaded
    });
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-markdown");
    click(cx, "markdown-preview");
    cx.simulate_keystrokes("escape");
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content.starts_with("# After"));
    cx.update(|_, cx| assert!(view.read(cx).rendered.is_none()));
}

#[gpui::test]
fn drafts_batch_close_and_tab_save(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    cx.update(|_, cx| view.update(cx, |s, _| s.settings.tab_limit = 1));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    cx.simulate_input("one");
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content.contains("func makeReport"));
    click(cx, "source-lock");
    cx.simulate_input("two");
    cx.run_until_parked();
    // Keep the save target comfortably larger than the visible mark, even
    // on a background tab. The file tree uses the same mark without a button.
    for (dot, parent) in [
        ("dirty-tab-dot-0", "dirty-tab-0"),
        ("dirty-tab-dot-1", "dirty-tab-1"),
        ("dirty-file-dot-0", "file-0"),
        ("dirty-file-dot-1", "file-1"),
    ] {
        let parent = cx.debug_bounds(parent).unwrap();
        let bounds = cx.debug_bounds(dot).unwrap();
        assert!(parent.size.width >= px(16.) && parent.size.height >= px(16.));
        assert_eq!(bounds.size, gpui::size(px(6.), px(6.)), "{dot}");
        assert!(
            (bounds.center().y - parent.center().y).abs() <= px(1.),
            "{dot}"
        );
    }
    let close_all = |cx: &mut gpui::VisualTestContext| {
        let tab = cx.debug_bounds("tab-container-0").unwrap();
        let p = tab.center();
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_keystrokes("up enter");
        assert!(has_dialog(cx));
    };
    close_all(cx);
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).reading.tabs.paths().len(), 2));
    click(cx, "dirty-tab-0");
    poll_until(&view, cx, |s| !s.busy && s.tools.drafts.is_empty());
    assert!(
        std::fs::read_to_string(tmp.path().join("a.go"))
            .unwrap()
            .starts_with("one")
    );
    cx.update(|_, cx| assert!(view.read(cx).tools.modified));
    click(cx, "tab-container-0");
    poll_until(&view, cx, |s| s.content.starts_with("one"));
    click(cx, "source-lock");
    cx.simulate_input("three");
    close_all(cx);
    answer_dialog(cx, "保存");
    poll_until(&view, cx, |s| s.reading.tabs.paths().is_empty() && !s.busy);
    assert!(
        std::fs::read_to_string(tmp.path().join("a.go"))
            .unwrap()
            .contains("three")
    );
    assert!(
        std::fs::read_to_string(tmp.path().join("b.go"))
            .unwrap()
            .starts_with("two")
    );
}

#[gpui::test]
fn settings_columns_center_on_resize_and_search(cx: &mut TestAppContext) {
    use super::settings::Section::*;
    let (view, cx) = workspace(cx);
    cx.simulate_keystrokes("cmd-,");
    let centered = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let pane = cx.debug_bounds("settings-content").unwrap();
        let column = cx.debug_bounds("settings-column").unwrap();
        assert!(
            (pane.center().x - column.center().x).abs() <= px(1.),
            "{pane:?} {column:?}"
        );
        assert_eq!(column.size.width, pane.size.width.min(px(940.)));
        let heading = cx.debug_bounds("settings-heading").unwrap();
        assert_eq!(heading.left(), column.left());
        assert_eq!(heading.right(), column.right());
    };
    for (id, section) in [
        ("settings-general", General),
        ("settings-appearance", Appearance),
        ("settings-editor", Editor),
        ("settings-files", Files),
        ("settings-markdown", Markdown),
        ("settings-search", Search),
        ("settings-languages", Languages),
        ("settings-git", Git),
        ("settings-terminal", Terminal),
        ("settings-keys", Keys),
        ("settings-logs", Logs),
        ("settings-about", About),
    ] {
        click(cx, id);
        centered(cx);
        cx.update(|_, cx| assert_eq!(view.read(cx).settings_section, section));
    }
    cx.simulate_resize(size(px(860.), px(820.)));
    centered(cx);
    let column = cx.debug_bounds("settings-column").unwrap();
    let product = cx.debug_bounds("about-product").unwrap();
    assert!(
        product.left() - column.left() >= px(16.) && column.right() - product.right() >= px(16.)
    );
    assert!((product.center().x - column.center().x).abs() <= px(1.));
    cx.simulate_resize(size(px(1600.), px(820.)));
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("自动检查更新");
    centered(cx);
    click(cx, "find-about");
    cx.update(|_, cx| assert!(view.read(cx).settings_query.read(cx).value().is_empty()));
    assert!(cx.debug_bounds("check-updates").is_some());
    for _ in 0..2 {
        cx.simulate_keystrokes("cmd-1");
        centered(cx);
    }
}

#[gpui::test]
fn preferences_search_files_and_about(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let f = std::fs::File::open(tmp.path().join("a.go")).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(5000))
        .unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-,");
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("双击标签栏");
    cx.run_until_parked();
    let width = cx.debug_bounds("settings-content").unwrap().size.width;
    for _ in 0..2 {
        cx.simulate_keystrokes("cmd-1");
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-content").unwrap().size.width > width);
        cx.simulate_keystrokes("cmd-1");
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("settings-content").unwrap().size.width,
            width
        );
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).settings_query.read(cx).value().as_ref(),
                "双击标签栏"
            )
        });
    }
    cx.run_until_parked();
    click(cx, "new-file-double");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).page == Page::Settings));
    click(cx, "settings-about");
    assert!(cx.debug_bounds("about-product").unwrap().size.width > px(300.));
    assert!(cx.debug_bounds("about-notes").is_none());
    assert!(cx.debug_bounds("about-license").is_some());
    click(cx, "copy-build");
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            concat!("Alula ", env!("CARGO_PKG_VERSION"))
        );
    });
    click(cx, "settings-files");
    click(cx, "tree-details");
    click(cx, "tree-sort-1");
    let before = cx.debug_bounds("tree-details").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: before.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("tree-details").unwrap().top() < before.top());
    click(cx, "relative-path-1");
    cx.simulate_keystrokes("escape");
    poll_until(&view, cx, |s| s.tree[0].path.ends_with("b.go"));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.settings.relative_backslash);
        assert!(s.tree_info.tooltip("a.go".as_ref()).contains(" B "));
        assert_eq!(s.selected.as_deref(), Some(std::path::Path::new("a.go")));
    });
    let position = cx.debug_bounds("tabs-empty").unwrap().center();
    cx.simulate_click(position, Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None));
    cx.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None));
    cx.simulate_input("标签栏新建");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "标签栏新建"));
    assert!(tmp.path().join("未命名.md").exists());
}

#[gpui::test]
fn general_appearance_and_git_preferences(cx: &mut TestAppContext) {
    use gpui_component::ActiveTheme;
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let file = tmp.path().join("a.go");
    assert!(
        std::process::Command::new("git")
            .current_dir(tmp.path())
            .args(["add", "a.go"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(&file, "changed").unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.change_counts() == (2, 1));
    let height = cx.debug_bounds("file-0").unwrap().size.height;
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-general");
    click(cx, "confirm-close");
    click(cx, "auto-save-1");
    click(cx, "settings-appearance");
    click(cx, "compact-rows");
    click(cx, "ui-size-plus");
    click(cx, "accent-2");
    click(cx, "settings-git");
    click(cx, "git-all");
    click(cx, "git-counts");
    click(cx, "git-staged");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-0").unwrap().size.height < height);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.timeline.branch.as_deref(), Some("HEAD"));
        assert!(s.change_rows("").entries[0].staged);
        assert!(s.settings.confirm_close && !s.settings.git_line_counts);
        assert_eq!(cx.theme().font_size, px(17.));
        assert_eq!(cx.theme().primary, gpui::rgb(0x087e75).into());
    });
    assert!(!cx.simulate_close());
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    click(cx, "source-lock");
    let elapsed = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |s, _| {
                let time = s.tools.last_edit.as_mut().expect("edit arms auto save");
                *time -= std::time::Duration::from_secs(3);
            })
        });
    };
    cx.simulate_input("draft");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "changed");
    elapsed(cx);
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "draftchanged");
    cx.simulate_input("again");
    click(cx, "close-tab-0");
    assert!(has_dialog(cx));
    elapsed(cx);
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.poll(w, cx);
            assert!(!s.tools.saving);
        })
    });
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    cx.simulate_input("more");
    std::fs::write(&file, "external").unwrap();
    elapsed(cx);
    poll_until(&view, cx, |s| s.status.contains("保存失败"));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.last_edit.is_none() && s.tools.modified);
        assert!(s.reader.read(cx).value().contains("again"));
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "external");
    click(cx, "git");
    poll_until(&view, cx, |s| s.page == Page::Changes && s.content_loaded);
    click(cx, "code");
    poll_until(&view, cx, |s| s.tools.modified);
    cx.update(|_, cx| assert!(view.read(cx).tools.last_edit.is_none()));
}

#[gpui::test]
fn numeric_preferences_and_quiet_project_switch(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let first = test_repo(&view, cx);
    let _second = test_repo(&view, cx);
    let i = cx.update(|_, cx| {
        view.read(cx)
            .projects
            .iter()
            .position(|p| p == &first.path().canonicalize().unwrap())
            .unwrap()
    });
    click(
        cx,
        if i == 0 {
            "project-label-0"
        } else {
            "project-label-1"
        },
    );
    cx.run_until_parked();
    assert!(cx.debug_bounds("cancel-task").is_none());
    poll_until(&view, cx, |s| {
        !s.busy && s.root.as_deref() == Some(first.path().canonicalize().unwrap().as_path())
    });
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-files");
    for (text, value) in [("12", 12), ("invalid", 12), ("0", 0)] {
        click(cx, "tab-limit-number");
        cx.simulate_input(text);
        cx.simulate_keystrokes("enter");
        cx.update(|_, cx| assert_eq!(view.read(cx).settings.tab_limit, value));
    }
    click(cx, "tab-limit-plus");
    click(cx, "tab-limit-number");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("44");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).settings.tab_limit, 1);
        assert!(view.read(cx).page == Page::Settings)
    });
    click(cx, "tab-limit-number");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("27");
    click(cx, "settings-general");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).settings.tab_limit, 27));
    click(cx, "settings-terminal");
    click(cx, "terminal-size-number");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("19");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).settings.terminal_size, 19));
}

#[gpui::test]
fn outline_selection_and_file_search(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let code = "package demo\nconst fixed = 1\nfunc run() {\n\tactive := 0\n\tactive += active + inactive + active_2\n\tprintln(\"中文\", active)\n}\n";
    std::fs::write(tmp.path().join("a.go"), code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    assert_eq!(
        cx.debug_bounds("source-lock").unwrap().size,
        cx.debug_bounds("expand-reader").unwrap().size
    );
    click(cx, "drawer");
    poll_until(&view, cx, |s| s.drawers.outline.len() >= 2);
    let token = cx.update(|_, cx| view.read(cx).drawers.outline_token.clone());
    for (id, row) in [("outline-1", 2), ("outline-0", 1), ("outline-1", 2)] {
        click(cx, id);
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.content_loaded && Arc::ptr_eq(&token, &s.drawers.outline_token));
            assert_eq!(s.reader.read(cx).cursor_position().line, row);
        });
    }
    let position = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let i = code.find("active").unwrap() + 2;
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    let count_click = |cx: &mut gpui::VisualTestContext, click_count| {
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count,
            ..Default::default()
        });
        cx.run_until_parked();
    };
    let selection = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            let reader = view.read(cx).reader.clone();
            reader.update(cx, |r, cx| {
                let range = r.selected_text_range(false, w, cx).unwrap().range;
                code[range].to_owned()
            })
        })
    };
    count_click(cx, 1);
    count_click(cx, 2);
    assert_eq!(selection(cx), "active");
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (3, 0));
    count_click(cx, 3);
    assert_eq!(selection(cx), "\tactive := 0");
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (0, 0));
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("active");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-1-6").is_some());
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (6, 1));
    click(cx, "file-find-prev");
    assert!(cx.debug_bounds("find-count-6-6").is_some());
    click(cx, "file-find-next");
    cx.simulate_keystrokes("enter");
    assert!(cx.debug_bounds("find-count-2-6").is_some());
    cx.simulate_keystrokes("shift-enter shift-enter");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 5));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("中文");
    cx.run_until_parked();
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (1, 1));
    cx.simulate_input("x");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-0-0").is_some());
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (0, 0));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!view.read(cx).file_find_visible));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("a.go")).unwrap(),
        code
    );
}

#[gpui::test]
fn search_within_diff_and_long_document(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let text = format!(
        "package demo\n// token token\n{}// token\n",
        "// comment\n".repeat(120)
    );
    std::fs::write(tmp.path().join("a.go"), text).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("token");
    cx.run_until_parked();
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (2, 1));
    cx.simulate_keystrokes("shift-cmd-g");
    cx.run_until_parked();
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (1, 1));
    click(cx, "file-find-close");
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && !s.display.rows.is_empty()
    });
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("token");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-1-3").is_some());
    assert!(cx.debug_bounds("find-marks").is_some());
    click(cx, "file-find-next");
    assert!(cx.debug_bounds("find-count-2-3").is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        let line = s
            .rows
            .iter()
            .filter_map(|r| r.new.as_ref())
            .find(|l| l.text.contains("token token"))
            .unwrap();
        let colors: Vec<_> = s
            .matches
            .diff_styles(line, false)
            .map(|(_, style)| style.background_color)
            .collect();
        assert_eq!(
            colors,
            [
                Some(super::find::tint(false)),
                Some(super::find::tint(true))
            ]
        );
    });
    click(cx, "snapshot-new");
    cx.run_until_parked();
    assert_eq!(super::viewport::PAINTED_MATCHES.get().0, 2);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!view.read(cx).file_find_visible));
}

#[gpui::test]
fn custom_go_sdk_reaches_local_sources(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let sdk = tempfile::tempdir().unwrap();
    let installed = sdk.path().canonicalize().unwrap();
    for (path, body) in [
        ("src/runtime/runtime.go", "package runtime"),
        ("src/strings/strings.go", "package strings\nfunc Join(){}"),
        (
            "pkg/mod/demo.local/util@v1.0.0/helper.go",
            "package util\nfunc Sum(){}",
        ),
    ] {
        let file = installed.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, body).unwrap();
    }
    std::fs::write(
        tmp.path().join("go.mod"),
        "module main\nrequire demo.local/util v1.0.0\n",
    )
    .unwrap();
    let code = "package demo\nimport (\n\"strings\"\n\"demo.local/util\"\n)\nfunc f(){strings.Join();util.Sum()}\n";
    std::fs::write(tmp.path().join("a.go"), code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    cx.update(|_, cx| assert!(!view.read(cx).settings.lsp_enabled));
    poll_until(&view, cx, |s| s.go.detected.is_some());
    if let Ok(command) = std::env::var("ALULA_TEST_GOPLS") {
        click(cx, "lsp-command-3");
        click(cx, "sdk-input-3");
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(&command);
        click(cx, "sdk-apply-3");
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).settings.lsp_commands["go"], command);
            assert!(view.read(cx).server.is_none());
        });
        click(cx, "sdk-reset-3");
        cx.update(|_, cx| assert!(view.read(cx).settings.lsp_commands.is_empty()));
    }
    click(cx, "lsp-enabled");
    cx.update(|_, cx| assert!(view.read(cx).settings.lsp_enabled));
    click(cx, "lsp-enabled");
    config::expand_server(cx, "lsp-entry-3", "lsp-command-3");
    poll_until(&view, cx, |s| s.go.detected.is_some());
    click(cx, "sdk-input-0");
    cx.simulate_input("/invalid/go-root-for-test");
    click(cx, "sdk-apply-0");
    cx.run_until_parked();
    assert!(cx.debug_bounds("sdk-error-0").is_some());
    cx.update(|_, cx| assert!(view.read(cx).settings.go_root.is_none()));
    for (id, apply) in [
        ("sdk-input-0", "sdk-apply-0"),
        ("sdk-input-1", "sdk-apply-1"),
    ] {
        click(cx, id);
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(installed.to_str().unwrap());
        click(cx, apply);
        poll_until(&view, cx, |s| s.go.detected.is_some());
    }
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.go.detected.as_ref().unwrap().paths[2],
            Some(installed.join("pkg/mod"))
        );
    });
    cx.simulate_keystrokes("escape");
    for (name, path) in [
        ("Join", "src/strings/strings.go"),
        ("Sum", "pkg/mod/demo.local/util@v1.0.0/helper.go"),
    ] {
        click(cx, "file-0");
        poll_until(&view, cx, |s| s.content == code && s.content_loaded);
        let pos = cx.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let i = code.find(name).unwrap() + 1;
            s.reader
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        });
        cx.simulate_click(
            pos,
            Modifiers {
                platform: true,
                ..Default::default()
            },
        );
        poll_until(&view, cx, |s| {
            s.content_loaded && s.selected.as_ref() == Some(&installed.join(path))
        });
        cx.update(|_, cx| assert!(!view.read(cx).can_edit_source()));
    }
    cx.simulate_keystrokes("cmd-,");
    click(cx, "sdk-reset-0");
    click(cx, "sdk-reset-1");
    poll_until(&view, cx, |s| s.go.detected.is_some());
    cx.update(|_, cx| {
        assert!(
            view.read(cx).settings.go_root.is_none() && view.read(cx).settings.go_path.is_none()
        )
    });
}

#[gpui::test]
fn language_server_opt_in_and_stop(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    std::fs::write(tmp.path().join("go.mod"), "module demo\ngo 1.22\n").unwrap();
    std::fs::write(
        tmp.path().join("a.go"),
        "package demo\nfunc run(){_,_=makeReport(42)}\n",
    )
    .unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    poll_until(&view, cx, |s| s.go.detected.is_some());
    cx.update(|_, cx| assert!(view.read(cx).server.is_none()));
    click(cx, "lsp-command-3");
    click(cx, "sdk-input-3");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("/invalid/go-lsp-for-test");
    click(cx, "sdk-apply-3");
    assert!(cx.debug_bounds("sdk-error-3").is_some());
    click(cx, "sdk-reset-3");
    if let Ok(command) = std::env::var("ALULA_TEST_GOPLS") {
        click(cx, "sdk-input-3");
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(&command);
        click(cx, "sdk-apply-3");
        click(cx, "lsp-enabled");
        cx.simulate_keystrokes("escape");
        let p = cx.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let i = s.content.find("makeReport").unwrap() + 2;
            s.reader
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        });
        cx.simulate_click(
            p,
            Modifiers {
                platform: true,
                ..Default::default()
            },
        );
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content.contains("func makeReport")
        });
        cx.update(|_, cx| {
            let msg = view.read(cx).server.as_ref().unwrap().status();
            assert!(msg.contains("上次导航匹配"), "{msg}")
        });
        assert!(cx.debug_bounds("lsp-matched").is_some());
        cx.simulate_keystrokes("cmd-,");
        click(cx, "lsp-enabled");
        cx.update(|_, cx| assert!(view.read(cx).server.is_none()));
    }
}

#[gpui::test]
fn find_case_and_scrolled_geometry(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let code = "// context\n".repeat(7) + &"// 骑手 🎵 Rider RIDER rider\n".repeat(120);
    std::fs::write(repo.path().join("a.go"), code).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let pane = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-84.5))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("Rider");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-1-120").is_some());
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-13.5))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    click(cx, "file-find-case");
    assert!(cx.debug_bounds("find-count-1-360").is_some());
    let (row, highlight) = super::viewport::PAINT_RECT.get().unwrap();
    for y in [highlight.top() + px(1.), highlight.bottom() - px(1.)] {
        cx.simulate_click(point(highlight.center().x, y), Modifiers::default());
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).cursor_position().line as usize,
                row,
                "{highlight:?}"
            )
        });
    }
    cx.simulate_keystrokes("shift-cmd-g");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-360-360").is_some());
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(78.5))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    click(cx, "file-find-prev");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-359-360").is_some());
    let (row, highlight) = super::viewport::PAINT_RECT.get().unwrap();
    for y in [highlight.top() + px(1.), highlight.bottom() - px(1.)] {
        cx.simulate_click(point(highlight.center().x, y), Modifiers::default());
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader.read(cx).cursor_position().line as usize,
                row,
                "{highlight:?}"
            )
        });
    }
    click(cx, "file-find-case");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).settings.file_case_sensitive));
    cx.simulate_keystrokes("escape");
    click(cx, "git");
    poll_until(&view, cx, |s| {
        s.content_loaded && !s.display.rows.is_empty()
    });
    cx.simulate_keystrokes("cmd-f");
    click(cx, "file-find-case");
    assert!(cx.debug_bounds("find-count-1-360").is_some());
    cx.simulate_keystrokes("escape cmd-f");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-1-360").is_some());
}

#[gpui::test]
fn reopen_workspace_from_disk(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings_store = Some(store.clone());
            s.settings.record_recent = false;
        })
    });
    let _one = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let two = test_repo(&view, win);
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "git");
    poll_until(&view, win, |s| s.content_loaded && s.page == Page::Changes);
    assert!(win.simulate_close());
    let mut reopened = None;
    let (_, win) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Workspace::with_store(None, Some(store.clone()), w, cx));
        reopened = Some(v.clone());
        Root::new(v, w, cx)
    });
    let v = reopened.unwrap();
    win.simulate_resize(size(px(1400.), px(900.)));
    poll_until(&v, win, |s| s.content_loaded);
    win.update(|_, cx| {
        let s = v.read(cx);
        assert_eq!(
            s.root.as_ref().unwrap(),
            &two.path().canonicalize().unwrap()
        );
        assert!(s.page == Page::Changes);
        assert_eq!(s.projects.len(), 2);
        assert_eq!(s.selected.as_deref(), Some(std::path::Path::new("b.go")));
    });
    click(win, "code");
    poll_until(&v, win, |s| {
        s.content_loaded && s.content.contains("return n,nil")
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-general");
    click(win, "restore-reading");
    let settings = store.load().unwrap();
    assert!(
        !settings.restore_reading
            && settings.workspace.is_empty()
            && settings.active_project.is_none()
    );
}

#[gpui::test]
fn other_language_sdk_preferences(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let local = repo.path().join(".venv");
    std::fs::create_dir_all(local.join("lib/python3.12/site-packages")).unwrap();
    std::fs::write(local.join("pyvenv.cfg"), "version = 3.12.2").unwrap();
    let sdk = tempfile::tempdir().unwrap();
    let root = sdk.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("lib/python3.12")).unwrap();
    let header = root.join("include/python3.12/patchlevel.h");
    std::fs::create_dir_all(header.parent().unwrap()).unwrap();
    std::fs::write(&header, "#define PY_VERSION \"3.12.8\"").unwrap();
    let check_version = |cx: &mut gpui::VisualTestContext, expected: &str| {
        poll_until(&view, cx, |s| s.go.detected.is_some());
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).go.installations[&12].version.as_deref(),
                Some(expected)
            )
        });
    };
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    check_version(cx, "3.12.2");
    for id in [
        "sdk-summary-python",
        "sdk-summary-java",
        "sdk-summary-php",
        "sdk-summary-c",
        "sdk-summary-rust",
        "sdk-summary-typescript",
        "sdk-summary-javascript",
        "sdk-summary-vue",
    ] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    config::expand_server(cx, "lsp-entry-5", "lsp-command-5");
    cx.update(|_, cx| assert!(view.read(cx).go.installations[&12].path.ends_with(".venv")));
    click(cx, "sdk-input-12");
    cx.simulate_input(root.to_str().unwrap());
    click(cx, "sdk-apply-12");
    check_version(cx, "3.12.8");
    std::fs::write(&header, "#define PY_VERSION \"3.12.9\"").unwrap();
    config::reveal_tool(cx, "recheck-tools");
    click(cx, "recheck-tools");
    check_version(cx, "3.12.9");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.settings.sdk_roots["python"], root);
        assert!(s.server.is_none());
    });
    click(cx, "settings-general");
    click(cx, "settings-languages");
    config::reveal_tool(cx, "sdk-reset-12");
    click(cx, "sdk-reset-12");
    check_version(cx, "3.12.2");
    cx.update(|_, cx| assert!(view.read(cx).go.installations[&12].path.ends_with(".venv")));
    cx.update(|_, cx| assert!(view.read(cx).settings.sdk_roots.is_empty()));
}

#[gpui::test]
fn reopen_after_scrolling_without_moving_caret(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = (0..200)
        .map(|i| format!("// line {i}\n"))
        .collect::<String>();
    std::fs::write(repo.path().join("a.go"), &text).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    win.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-1688.5))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.reader.read(cx).cursor(), 0);
            s.settings_store = Some(store.clone());
        })
    });
    assert!(win.simulate_close());
    let mut reopened = None;
    let (_, win) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Workspace::with_store(None, Some(store.clone()), w, cx));
        reopened = Some(v.clone());
        Root::new(v, w, cx)
    });
    let v = reopened.unwrap();
    win.simulate_resize(size(px(1400.), px(900.)));
    poll_until(&v, win, |s| s.content_loaded);
    win.run_until_parked();
    win.update(|_, cx| {
        let s = v.read(cx);
        let row = s.reader.read(cx).cursor_position().line as usize;
        assert!((79..=82).contains(&row), "{row}");
        assert!(
            (0.0..f32::from(pane.size.height)).contains(&s.viewport.row_y(false, row)),
            "row={row} y={} pane={:?} actual={:?}",
            s.viewport.row_y(false, row),
            pane,
            s.reading.bounds[0].get()
        );
    });
}

mod color_schemes;
mod config;
mod constant_references;
mod markdown_batch;
mod markdown_diagrams;
mod markdown_editing;
mod markdown_export;
mod markdown_grid;
mod markdown_html_align;
mod markdown_inline;
mod markdown_insert;
mod markdown_navigation;
mod markdown_scroll;
mod markdown_selection;
mod markdown_showcase;
mod markdown_split;
mod rename;
mod thrift;
mod token_palette;
mod vue;

mod reader;

mod commit_buttons;
mod compare;
mod diff_action;
mod git_changes;
mod git_layout;
mod git_project;
mod git_refresh;
#[cfg(unix)]
mod git_refresh_activation;
mod git_refresh_drafts;
mod git_return;
mod source_project;

mod languages;

mod parent_search;
mod recents;
mod search_expiry;

mod cursor_history;
mod flicker;
mod navigation;

#[cfg(unix)]
mod navigation_cache;
mod navigation_feedback;
#[cfg(unix)]
mod navigation_progress;
mod spring;

#[gpui::test]
fn alula_live_markdown(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    click(cx, "new-file");
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None && view.read(cx).tools.editing));
    let path = tmp.path().join("未命名.md");
    assert!(path.exists());
    assert!(cx.debug_bounds("markdown-live").is_some());
    cx.simulate_input("# 标题");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("**内容**");
    cx.run_until_parked();
    let heading = &super::live_markdown::HEADING;
    assert_eq!(heading.get(), Some((px(16. * 1.50), Some(2))));
    cx.simulate_keystrokes("up");
    assert_eq!(heading.get().unwrap().1, Some(0));
    cx.simulate_keystrokes("down");
    assert_eq!(heading.get().unwrap().1, Some(2));
    click(cx, "markdown-toggle");
    cx.update(|_, cx| assert!(view.read(cx).rendered.is_none()));
    click(cx, "markdown-toggle");
    assert!(cx.debug_bounds("markdown-live").is_some());
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.tools.modified && !s.busy);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# 标题\n**内容**");
    click(cx, "source-lock");
    assert!(cx.debug_bounds("markdown").is_some());
    click(cx, "source-lock");
    assert!(cx.debug_bounds("markdown-live").is_some());
    click(cx, "new-file");
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None && view.read(cx).tools.editing));
    assert!(tmp.path().join("未命名 2.md").exists());
    named_file(cx);
    cx.simulate_input("随笔");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.tools.editing && !s.busy);
    assert!(tmp.path().join("随笔.md").exists());
    assert!(cx.debug_bounds("markdown-live").is_some());
}

#[gpui::test]
fn alula_brand(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    assert!(cx.debug_bounds("alula-logo").is_some());
    cx.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = false));
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-about");
    let area = cx.debug_bounds("alula-logo").unwrap();
    let tile = cx.debug_bounds("about-logo-tile").unwrap();
    assert_eq!(area.size, size(px(84.), px(84.)));
    assert_eq!(tile.size, size(px(64.), px(64.)));
    assert_eq!(tile.center(), area.center());
    if !alula_platform::prefers_reduced_motion() {
        assert!(super::content::LOGO_FRAME.get().is_some());
        let first = super::content::LOGO_FRAME.get();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(580));
        cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
        assert_ne!(first, super::content::LOGO_FRAME.get());
        cx.update(|_, cx| {
            view.update(cx, |s, cx| {
                s.settings.reduced_motion = true;
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert!(super::content::LOGO_FRAME.get().is_none());
        assert_eq!(cx.debug_bounds("about-logo-tile").unwrap(), tile);
    }
    click(cx, "copy-build");
    cx.update(|_, cx| {
        assert!(
            cx.read_from_clipboard()
                .unwrap()
                .text()
                .unwrap()
                .starts_with("Alula ")
        )
    });
}

#[gpui::test]
fn alula_live_draft_scroll_and_reopen(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let file = tmp.path().join("notes.md");
    let original = format!("# 标题\n{}", "中文 **粗体** 和 `code`\n".repeat(120));
    std::fs::write(&file, &original).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    click(cx, "source-lock");
    let column = cx.debug_bounds("markdown-live").unwrap();
    let row = point(column.left() + px(65.), column.top() + px(36.));
    cx.run_until_parked();
    cx.simulate_click(row, Modifiers::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 1));
    cx.simulate_input("草稿");
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), original));
    cx.simulate_keystrokes("shift-cmd-z");
    let changed = cx.update(|_, cx| view.read(cx).reader.read(cx).value());
    assert!(changed.contains("草稿"));
    cx.simulate_event(ScrollWheelEvent {
        position: column.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.simulate_click(row, Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).cursor_position().line > 5));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    click(cx, "tab-container-0");
    poll_until(&view, cx, |s| s.tools.editing && s.tools.modified);
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value(), changed));
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.tools.modified && !s.busy);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), changed.as_str());
    click(cx, "close-tab-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value(), changed));
}

#[gpui::test]
fn alula_new_file_in_directory(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let dir = tmp.path().join("docs");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("未命名.md"), "保留").unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    let p = cx.debug_bounds("file-0").unwrap().center();
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_keystrokes("down enter");
    cx.update(|_, cx| assert!(view.read(cx).dialog == Dialog::None && view.read(cx).tools.editing));
    cx.simulate_input("目录下新建");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "目录下新建"));
    assert!(dir.join("未命名 2.md").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("未命名.md")).unwrap(),
        "保留"
    );
    named_file(cx);
    cx.simulate_input("docs/未命名");
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert!(view.read(cx).tools.creation_error.is_some()));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(".gitignore");
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| s.tools.editing && !s.busy);
    assert!(tmp.path().join(".gitignore").exists());
}

#[test]
fn alula_bundle_identity() {
    let info = include_str!("../../../../resources/Info.plist");
    let plist = roxmltree::Document::parse_with_options(
        info,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap();
    for (key, value) in [
        ("CFBundleName", "Alula"),
        ("CFBundleDisplayName", "Alula"),
        ("CFBundleExecutable", "Alula"),
        ("CFBundleIdentifier", "com.alula.desktop"),
        ("CFBundleShortVersionString", env!("CARGO_PKG_VERSION")),
        ("CFBundleIconFile", "AppIcon"),
    ] {
        let entry = plist
            .descendants()
            .find(|n| n.has_tag_name("key") && n.text() == Some(key))
            .unwrap();
        assert_eq!(
            entry.next_sibling_element().and_then(|n| n.text()),
            Some(value),
            "{key}"
        );
    }
    let icon = include_bytes!("../../../../resources/AppIcon.icns");
    assert_eq!(&icon[..4], b"icns");
    assert_eq!(
        u32::from_be_bytes(icon[4..8].try_into().unwrap()) as usize,
        icon.len()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn alula_dock_icon_has_one_full_bleed_tile() {
    let temp = tempfile::tempdir().unwrap();
    let icons = temp.path().join("AppIcon.iconset");
    // iconutil decodes both PNG and the ARGB variants used for small sizes.
    let status = std::process::Command::new("/usr/bin/iconutil")
        .args(["-c", "iconset", "-o"])
        .arg(&icons)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/AppIcon.icns"
        ))
        .status()
        .unwrap();
    assert!(status.success());
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let n = size * scale;
            let path = icons.join(format!("icon_{size}x{size}{suffix}.png"));
            let icon = image::open(path).unwrap().to_rgba8();
            assert_eq!(icon.dimensions(), (n, n));
            assert!(icon.pixels().all(|p| p[3] == 255));
            // The tile's white top and icy lower edge should extend through
            // the former preview margin, with no inset outline or shadow.
            for x in [0, n / 2, n - 1] {
                assert!(icon[(x, 0)][0] >= 250, "{n}px top edge");
                assert!(icon[(x, n - 1)][0] >= 230, "{n}px bottom edge");
            }
            let blue = |x: u32| icon[(x, n / 2)][2].saturating_sub(icon[(x, n / 2)][0]) > 48;
            assert!((0..n).any(blue), "{n}px missing wing");
        }
    }
}

#[test]
fn alula_packaged_images() {
    use image::AnimationDecoder;
    let bytes = include_bytes!("../../../../resources/alula.webp");
    let decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes)).unwrap();
    let frames = decoder.into_frames().collect_frames().unwrap();
    assert!(frames.len() > 2);
    assert_ne!(frames[0].buffer(), frames[frames.len() / 2].buffer());
    // The source WebP has a dark translucent shadow next to the tile.
    // The four straight edges uploaded to GPUI must stay bright and opaque.
    let check_edges = |tile: &gpui::RenderImage| {
        let side = tile.size(0).width.0 as usize;
        let pixels = tile.as_bytes(0).unwrap();
        for i in side / 4..3 * side / 4 {
            for (x, y) in [(i, 0), (i, side - 1), (0, i), (side - 1, i)] {
                let offset = 4 * (y * side + x);
                let pixel = &pixels[offset..offset + 4];
                assert_eq!(pixel[3], 255, "shadow at {x},{y}");
                assert!(pixel[..3].iter().all(|&v| v > 200), "dark rim at {x},{y}");
            }
        }
    };
    check_edges(&super::content::about_frame(None).1);
    let mut elapsed = std::time::Duration::ZERO;
    for (i, frame) in frames.iter().enumerate() {
        let (index, tile) = super::content::about_frame(Some(elapsed));
        assert_eq!(index, i);
        check_edges(&tile);
        elapsed += std::time::Duration::from(frame.delay());
    }
    assert_eq!(elapsed.as_millis(), 2000);
    let mark = image::load_from_memory(include_bytes!("../../../../resources/alula.png")).unwrap();
    assert_eq!(mark.width(), frames[0].buffer().width());
}

// A hidden separator never reaches the paint callback. Check that its
// neighbors are on screen, touch vertically and have no shaped row between.
#[track_caller]
fn assert_hidden_table_separator(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    header: usize,
) {
    win.update(|_, cx| {
        let reader = view.read(cx).reader.read(cx);
        let shaped = |row| {
            reader
                .visible_code_bytes(row, px(0.)..px(500.), 0)
                .is_some()
        };
        assert!(shaped(header) && !shaped(header + 1) && shaped(header + 2));
    });
    super::live_markdown::FRAME.with_borrow(|frame| {
        let header = frame.tables[0].0;
        let body = frame.tables[1].0;
        assert!((header.bottom() - body.top()).abs() < px(0.01));
    });
}

#[gpui::test]
fn alula_rendered_blocks(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let doc = "| 名字 | 值 |\n| :--- | ---: |\n| 你好 | 42 |\n\n```rust\nlet count = 123;\n```\n\n> 引用\n- [x] 完成\n\n---\n\n";
    std::fs::write(repo.path().join("notes.md"), doc).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    let seen = super::live_markdown::BLOCKS.take();
    assert_hidden_table_separator(&view, cx, 0);
    assert!(seen.aligned_cell && seen.centered_header, "{seen:?}");
    assert!(
        seen.code && seen.quote && seen.bullet && seen.rule,
        "{seen:?}"
    );
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.left() + px(24.), area.top() + px(37.)),
        Modifiers::default(),
    );
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 2));
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    cx.simulate_click(
        point(area.left() + px(160.), area.top() + px(37.)),
        Modifiers::default(),
    );
    cx.simulate_input("新");
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .contains("| 你好新 | 42 |")
        )
    });
    cx.simulate_keystrokes("cmd-z cmd-down");
    cx.run_until_parked();
    cx.simulate_click(
        point(area.right() - px(48.), area.top() + px(37.)),
        Modifiers::default(),
    );
    cx.simulate_input("9");
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .contains("| 你好 | 942 |")
        )
    });
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_click(
        point(area.left() + px(56.), area.top() + px(110.)),
        Modifiers::default(),
    );
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 5));
    cx.simulate_input("test");
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), doc));
}

#[gpui::test]
fn alula_type_blocks_without_dialog(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    super::live_markdown::BLOCKS.take();
    cx.simulate_input("| A | B |");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("| --- | ---: |");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("| 测试 | 12 |");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("```rust");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("let n = 123;");
    cx.simulate_keystrokes("cmd-down enter");
    cx.run_until_parked();
    let flags = super::live_markdown::BLOCKS.take();
    assert!(flags.aligned_cell && flags.code);
    let expected = "| A | B |\n| --- | ---: |\n| 测试 | 12 |\n\n```rust\nlet n = 123;\n```\n";
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), expected));
    click(cx, "new-file");
    cx.simulate_input("第二个草稿");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "第二个草稿"));
    click(cx, "tab-container-0");
    poll_until(&view, cx, |s| {
        s.selected.as_deref() == Some(std::path::Path::new("未命名.md")) && s.tools.modified
    });
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        expected
    );
}

#[gpui::test]
fn alula_rich_read_and_edit(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let doc = "```SQL\nSELECT 'hello', 123 FROM people;\n```\n\n| 名字 | 值 |\n| :--- | ---: |\n| 中文 | 42 |\n\n```mermaid\nflowchart LR\n A[写作] --> B[预览]\n```\n\n$$\nx^2 + y^2\n$$\n\n尾部 $a^2$ :rocket:";
    std::fs::write(repo.path().join("notes.md"), doc).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    cx.run_until_parked();
    assert!(super::live_markdown::BLOCKS.with_borrow(|b| b.code));
    assert!(super::live_markdown::FRAME.with_borrow(|f| !f.tables.is_empty()));
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    assert_eq!(super::live_markdown::figures::PAINTED.get(), 3);
    assert_eq!(
        super::live_markdown::inline::DRAWN_INLINE.get(),
        doc.find("$a^2$")
    );
    cx.update(|_, cx| assert!(view.read(cx).rendered.as_ref().unwrap().contains("🚀")));
    click(cx, "source-lock");
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("markdown-live").is_some());
    assert_eq!(super::live_markdown::figures::PAINTED.get(), 3);
    click(cx, "markdown-toggle");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), doc));
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("新增");
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), doc));
}

#[gpui::test]
fn alula_table_plain_input(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let value =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| view.read(cx).reader.read(cx).value());
    cx.simulate_input("|");
    cx.simulate_keystrokes("enter");
    assert_eq!(value(cx).as_str(), "|\n");
    cx.simulate_input("|名称|数量");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("| 名字 | 值 |");
    cx.simulate_keystrokes("enter");
    assert_eq!(value(cx).as_str(), "|\n|名称|数量\n\n| 名字 | 值 |\n");
    cx.simulate_input("| --- | ---: |\n| 绿茶 | 2 |");
    let before = value(cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(value(cx).lines().count(), before.lines().count());
    assert_eq!(value(cx).matches('|').count(), before.matches('|').count());
    assert!(cx.debug_bounds("markdown-table-insert").is_none());
}

#[gpui::test]
fn alula_color_contrast(cx: &mut TestAppContext) {
    let (_view, cx) = workspace(cx);
    cx.update(|_, cx| {
        let theme = &cx.theme().highlight_theme;
        for (lang, source) in [
            ("rust", "let value = \"hi\"; // note"),
            ("python", "def read(): return 'hi' # note"),
            ("SQL", "SELECT 'hi', 123 FROM users;"),
            ("ts", "const x: number = 42; // note"),
            ("go", "var x = \"hi\" // note"),
        ] {
            let styles = super::live_markdown::syntax::styles(lang, source, theme);
            let mut colors = vec![];
            for (_, style) in styles {
                if let Some(color) = style.color
                    && !colors.contains(&color)
                {
                    colors.push(color);
                }
            }
            assert!(colors.len() >= 3, "{lang} {colors:?}");
        }
    });
}

#[gpui::test]
fn alula_edit_diagram_and_recover(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let doc = "```mermaid\nflowchart LR\nA-->B\n```\n\n尾部";
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(doc.to_owned())));
    cx.simulate_keystrokes("cmd-v");
    let redraw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
    };
    redraw(cx);
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.left() + px(78.), area.top() + px(37.)),
        Modifiers::default(),
    );
    redraw(cx);
    assert!(cx.debug_bounds("markdown-mermaid").is_some());
    cx.simulate_keystrokes("home");
    cx.simulate_input("invalid-");
    redraw(cx);
    assert!(cx.debug_bounds("markdown-diagram-error").is_some());
    cx.simulate_keystrokes("cmd-z");
    redraw(cx);
    assert!(cx.debug_bounds("markdown-mermaid").is_some());
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), doc));
    cx.simulate_keystrokes("shift-cmd-z");
    redraw(cx);
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .reader
                .read(cx)
                .value()
                .contains("invalid-flowchart")
        )
    });
    cx.simulate_keystrokes("cmd-z");
    redraw(cx);
    super::live_markdown::figures::PAINTED.set(0);
    cx.simulate_keystrokes("cmd-down");
    redraw(cx);
    cx.update(|_, cx| {
        let input = view.read(cx).reader.read(cx);
        assert_eq!(input.value().as_str(), doc);
        assert_eq!(input.cursor(), doc.len());
    });
    assert_eq!(super::live_markdown::figures::PAINTED.get(), 1);
}

#[gpui::test]
fn alula_table_edit_in_grid(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    click(cx, "new-file");
    let table = "| 名称 | 数量 |\n| --- | ---: |\n| 绿茶 | 2 |\n|  |  |\n\n正文";
    cx.simulate_input(table);
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    let value =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| view.read(cx).reader.read(cx).value());
    let cell = |x, y| point(area.left() + px(x), area.top() + px(y));
    cx.simulate_click(cell(90., 62.), Modifiers::default());
    cx.run_until_parked();
    super::live_markdown::BLOCKS.take();
    cx.simulate_input("红茶");
    cx.run_until_parked();
    assert!(value(cx).contains("| 红茶 |  |"), "{}", value(cx));
    let painted = super::live_markdown::BLOCKS.take();
    assert_hidden_table_separator(&view, cx, 0);
    assert!(
        painted.aligned_cell && painted.centered_header,
        "{painted:?}"
    );
    cx.simulate_click(
        point(area.right() - px(70.), area.top() + px(62.)),
        Modifiers::default(),
    );
    cx.simulate_input("15");
    let expected = table.replace("|  |  |", "| 红茶 | 15 |");
    assert_eq!(value(cx).as_str(), expected);
    cx.simulate_keystrokes("cmd-z shift-cmd-z");
    assert_eq!(value(cx).as_str(), expected);
    // The lower part of the one-line header still belongs to its cell.
    cx.simulate_click(cell(110., 21.), Modifiers::default());
    cx.simulate_input("列");
    assert!(
        value(cx).starts_with("| 名称列 | 数量 |\n| --- | ---: |"),
        "{}",
        value(cx)
    );
    cx.simulate_keystrokes("down");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 2));
    cx.simulate_keystrokes("up");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor_position().line, 0));
    cx.simulate_keystrokes("cmd-z");
    assert!(cx.debug_bounds("input-scrollbar").is_none());
    click(cx, "markdown-toggle");
    assert_eq!(value(cx).as_str(), expected);
    assert!(cx.debug_bounds("input-scrollbar").is_some());
    // Debug selectors can survive a frame swap. Check fresh grid paint.
    click(cx, "markdown-toggle");
    assert_hidden_table_separator(&view, cx, 0);
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        expected
    );
    click(cx, "source-lock");
    assert!(super::live_markdown::FRAME.with_borrow(|f| !f.tables.is_empty()));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content.contains("func run"));
    click(cx, "close-tab-0");
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some() && !s.busy);
    assert!(super::live_markdown::FRAME.with_borrow(|f| !f.tables.is_empty()));
    click(cx, "source-lock");
    assert_eq!(value(cx).as_str(), expected);
}

#[gpui::test]
fn alula_table_compose_in_empty_cell(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("| | | |\n|---|---|---|\n| | | |\n| 地方 | | |\n\n末行");
    cx.run_until_parked();
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.center().x, area.top() + px(37.)),
        Modifiers::default(),
    );
    let reader = cx.update(|_, cx| view.read(cx).reader.clone());
    for preedit in ["d", "di", "difang"] {
        cx.update(|w, cx| {
            reader.update(cx, |r, cx| {
                r.replace_and_mark_text_in_range(None, preedit, None, w, cx);
            })
        });
        cx.run_until_parked();
        assert_hidden_table_separator(&view, cx, 0);
        cx.update(|_, cx| {
            let text = reader.read(cx).value();
            assert!(
                text.lines()
                    .nth(2)
                    .unwrap()
                    .split('|')
                    .nth(2)
                    .unwrap()
                    .trim()
                    == preedit,
                "{text}"
            );
        });
    }
    cx.simulate_input("地方");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let text = reader.read(cx).value();
        assert!(!reader.read(cx).has_marked_text());
        assert_eq!(
            text.lines()
                .nth(2)
                .unwrap()
                .split('|')
                .nth(2)
                .unwrap()
                .trim(),
            "地方"
        );
    });
    cx.simulate_click(
        point(area.right() - px(35.), area.top() + px(37.)),
        Modifiers::default(),
    );
    cx.simulate_input("末列");
    cx.update(|_, cx| {
        let text = reader.read(cx).value();
        assert_eq!(
            text.lines()
                .nth(2)
                .unwrap()
                .split('|')
                .nth(3)
                .unwrap()
                .trim(),
            "末列"
        );
    });
}

#[gpui::test]
fn alula_table_empty_rows(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    cx.simulate_input("| df | | |\n|---|---|---|\n| | | |\n| | | |\n\n尾");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    click(cx, "source-lock");
    let rows = super::live_markdown::FRAME.with_borrow(|f| f.tables.clone());
    let header = rows[0].0;
    for row in [rows[1].0, rows[2].0] {
        assert!(
            row.size.height >= header.size.height - px(1.),
            "{header:?} {row:?}"
        );
    }
}

#[gpui::test]
fn alula_live_typing_stays_still(cx: &mut TestAppContext) {
    use super::live_markdown::CARET_ROWS;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_input(&format!("{}末行", "正文\n".repeat(60)));
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("input-scrollbar").is_none());
    let bottom = *CARET_ROWS.take().last().unwrap();
    assert!(
        bottom > area.bottom() - px(55.) && bottom < area.bottom(),
        "{bottom:?}"
    );
    for key in ["a", "b", "c", "backspace", "d"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        let rows = CARET_ROWS.take();
        assert!(
            !rows.is_empty() && rows.iter().all(|y| (*y - bottom).abs() < px(1.)),
            "bottom={bottom:?} {key}: {rows:?}"
        );
    }
    cx.simulate_keystrokes("enter enter backspace");
    cx.run_until_parked();
    assert!((*CARET_ROWS.take().last().unwrap() - bottom).abs() < px(1.));
    cx.simulate_keystrokes("cmd-up");
    cx.run_until_parked();
    let top = *CARET_ROWS.take().last().unwrap();
    assert!((top - area.top()).abs() < px(2.));
    cx.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.simulate_click(area.center(), Modifiers::default());
    cx.run_until_parked();
    let middle = *CARET_ROWS.take().last().unwrap();
    cx.simulate_input("中");
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).cursor_position().line > 20));
    assert!(
        CARET_ROWS
            .take()
            .iter()
            .all(|y| (*y - middle).abs() < px(1.))
    );
}

#[gpui::test]
fn alula_code_panel(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let source = "地方\n```sql\nSELECT '甲', 42;\n```\n正文";
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(source.to_owned())));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    super::live_markdown::assert_code_panel();
    let area = cx.debug_bounds("markdown-live").unwrap();
    cx.simulate_click(
        point(area.left() + px(19.), area.top() + px(61.)),
        Modifiers::default(),
    );
    cx.simulate_input("X");
    cx.update(|_, cx| assert!(view.read(cx).reader.read(cx).value().contains("XSELECT")));
    cx.simulate_keystrokes("cmd-z");
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), source));
    click(cx, "markdown-toggle");
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    super::live_markdown::assert_code_panel();
}

#[gpui::test]
fn alula_immediate_fence(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let value =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| view.read(cx).reader.read(cx).value());
    click(cx, "new-file");
    cx.simulate_input("前文");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("``");
    assert_eq!(value(cx).as_str(), "前文\n``");
    cx.simulate_input("`");
    assert_eq!(value(cx).as_str(), "前文\n```\n\n```");
    cx.simulate_keystrokes("backspace");
    assert_eq!(value(cx).as_str(), "前文\n``");
    cx.simulate_input("`sql");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("SELECT '中文', 42;");
    let expected = "前文\n```sql\nSELECT '中文', 42;\n```";
    assert_eq!(value(cx).as_str(), expected);
    cx.simulate_keystrokes("cmd-down enter");
    cx.simulate_input("尾部");
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("未命名.md")).unwrap(),
        format!("{expected}\n尾部")
    );
    click(cx, "new-file");
    cx.simulate_input("```");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(value(cx).as_str(), "``");
    cx.simulate_keystrokes("shift-cmd-z");
    assert_eq!(value(cx).as_str(), "```\n\n```");
    click(cx, "new-file");
    cx.simulate_input("```");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("hello");
    assert_eq!(value(cx).as_str(), "```\nhello\n```");
    click(cx, "new-file");
    cx.simulate_input("说明 ```");
    assert_eq!(value(cx).as_str(), "说明 ```");
    click(cx, "new-file");
    click(cx, "markdown-toggle");
    cx.simulate_input("```");
    assert_eq!(value(cx).as_str(), "```");
}

#[gpui::test]
fn alula_fences_next_to_existing_code(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "new-file");
    let existing = "\n```\n原文\n```\n\n```\n另一段\n```";
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(existing.to_owned())));
    cx.simulate_keystrokes("cmd-v cmd-up");
    cx.simulate_input("```");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            format!("```\n\n```{existing}")
        )
    });
    cx.simulate_keystrokes("cmd-z backspace backspace cmd-up down down down end backspace");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            existing.replacen("原文\n```", "原文\n``", 1)
        )
    });
    click(cx, "new-file");
    cx.simulate_input("~~~js");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("const x = 1;");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            "~~~js\nconst x = 1;\n~~~"
        )
    });
}
mod table_tools;

#[gpui::test]
fn scoped_regex_preview_and_file_find_keep_the_active_hit(cx: &mut TestAppContext) {
    use std::time::Duration;
    let (view, cx) = workspace(cx);
    let temp = test_repo(&view, cx);
    let line = format!("// {}entry17 entry18x entry19", "汉字 ".repeat(100));
    std::fs::write(temp.path().join("a.go"), format!("package demo\n{line}\n")).unwrap();
    cx.simulate_keystrokes("shift-cmd-f");
    click(cx, "search-regex");
    click(cx, "search-word");
    click(cx, "project-query");
    cx.simulate_input(r"entry\d+");
    click(cx, "search-scope");
    cx.simulate_input("b.go");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| {
        !s.lookup.loading && s.status.starts_with("0 条结果")
    });
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("*.go, !b.go");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits.len(), 2);
        assert_eq!(s.preview.read(cx).cursor_position().line, 1);
        assert!(s.search_scope.read(cx).focus_handle(cx).is_focused(w));
    });
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (2, 1));
    cx.simulate_keystrokes("down");
    poll_until(&view, cx, |s| {
        s.reading.hit == 1 && s.lookup.pending_preview.is_none()
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(std::path::Path::new("a.go")));
        assert!(s.reader.read(cx).value()[s.reader.read(cx).cursor()..].starts_with("entry19"));
    });
    cx.simulate_keystrokes("cmd-f");
    click(cx, "file-find-regex");
    cx.simulate_input(r"entry\d+");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-count-1-3").is_some());
    click(cx, "file-find-word");
    assert_eq!(super::viewport::PAINTED_MATCHES.get(), (2, 1));
    assert!(cx.debug_bounds("find-marks").is_some());
    cx.simulate_keystrokes("shift-enter");
    assert!(cx.debug_bounds("find-count-2-2").is_some());
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("[");
    cx.run_until_parked();
    assert!(cx.debug_bounds("find-pattern-error").is_some());
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!view.read(cx).file_find_visible));
}

mod reading_ux;
mod right_tabs;
mod source_changes;
mod tab_layout;

mod language_jumps;

mod compact_tree;

mod disk_changes;
mod large_outline;
mod long_lines;
mod markdown_outline;
mod markdown_source;

mod symbol_hover;

mod quick_open;

mod polish;

mod reader_signals;
mod review_polish;

mod feedback;
mod workbench_polish;

mod assistance;

// The application and gpui-component both use a process-wide locale. Run the
// interaction in a child so concurrent tests keep their original locale.
#[gpui::test]
fn switch_interface_language(cx: &mut TestAppContext) {
    use alula_platform::{
        SettingsStore,
        i18n::{UiLanguage, tr},
    };
    const CHILD: &str = "ALULA_TEST_LOCALE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ui::virtual_tests::switch_interface_language"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_resize(size(px(1000.), px(640.)));
    win.simulate_keystrokes("cmd-,");
    click(win, "ui-language-1");
    assert_eq!(tr("文件"), "文件");
    win.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(
            crate::application_menus(&s.shortcut_runtime)[1]
                .name
                .as_ref(),
            "文件"
        );
        s.query
            .clone()
            .update(cx, |i, cx| i.set_value("文件/设置.rs", w, cx));
    });
    click(win, "ui-language-2");
    win.run_until_parked();
    assert_eq!(store.load().unwrap().ui_language, UiLanguage::English);
    assert_eq!(&*gpui_component::locale(), "en");
    assert_eq!(tr("查看冲突"), "View Conflicts");
    assert_eq!(tr("插入图片"), "Insert Image");
    assert_eq!(tr("检查更新"), "Check for Updates");
    assert_eq!(tr("终端"), "Terminal");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            crate::application_menus(&s.shortcut_runtime)[1]
                .name
                .as_ref(),
            "File"
        );
        assert_eq!(s.query.read(cx).value().as_ref(), "文件/设置.rs");
        assert_eq!(crate::shortcuts::catalog()[0].title, "Quick Open");
    });
    click(win, "back-workspace");
    let repo = test_repo(&view, win);
    let path = repo.path().join("设置.md");
    let text = "中文 Hello 🌍";
    std::fs::write(&path, text).unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| !s.busy && s.rendered.is_some());
    let count = win.debug_bounds("markdown-count-3-8").unwrap();
    assert!(count.right() <= win.debug_bounds("markdown-export").unwrap().left());
    win.simulate_keystrokes("cmd-,");
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("INTERFACE language");
    win.run_until_parked();
    let bounds = win.debug_bounds("ui-language-1").unwrap();
    assert!(bounds.right() <= px(1000.));
    click(win, "ui-language-1");
    assert_eq!(&*gpui_component::locale(), "zh-CN");
    assert_eq!(store.load().unwrap().ui_language, UiLanguage::Chinese);
    assert_eq!(tr("查看冲突"), "查看冲突");
    click(win, "back-workspace");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(std::path::Path::new("设置.md")));
        assert_eq!(s.reader.read(cx).value().as_str(), text);
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
}
