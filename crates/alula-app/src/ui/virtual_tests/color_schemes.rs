use super::*;
use alula_platform::SettingsStore;
use std::fs;

fn import(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    files: Vec<std::path::PathBuf>,
) {
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.test_picker = Some(Box::new(move |opts| {
                assert!(opts.files && !opts.directories && opts.multiple);
                Ok(Some(files))
            }));
        })
    });
    click(win, "import-icls");
}

fn open_picker(win: &mut gpui::VisualTestContext) {
    click(win, "color-theme-picker");
    win.run_until_parked();
    assert!(win.debug_bounds("color-theme-list").is_some());
}

fn current(win: &mut gpui::VisualTestContext, id: &'static str) {
    win.run_until_parked();
    assert!(win.debug_bounds(id).is_some(), "{id}");
}

fn feedback(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    prefix: &str,
    warning: bool,
) {
    current(win, "feedback-toast");
    win.update(|w, cx| {
        let s = view.read(cx);
        let (_, message, warn) = s.toast.as_ref().unwrap();
        assert!(message.starts_with(prefix), "{message}");
        assert_eq!(*warn, warning);
        assert!(s.feedback_toast(w, cx).is_some());
        assert!(!s.status.contains(prefix));
    });
}

#[gpui::test]
fn color_feedback_expires_after_returning_to_code(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    win.update(|_, cx| view.update(cx, |s, _| s.status = "其他操作的状态".into()));
    click(win, "color-hex");
    win.simulate_input("#5588AA");
    click(win, "apply-color");
    let advance = |win: &mut gpui::VisualTestContext, ms| {
        win.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        win.run_until_parked();
    };
    advance(win, 1300);
    open_picker(win);
    click(win, "color-remove-自定义");
    answer_dialog(win, "删除");
    feedback(&view, win, "已删除配色「自定义」", false);
    win.simulate_keystrokes("escape");
    advance(win, 950);
    feedback(&view, win, "已删除配色「自定义」", false);
    advance(win, 1150);
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code);
        assert_eq!(s.status, "其他操作的状态");
        assert!(s.toast.is_none());
        assert!(s.feedback_toast(w, cx).is_none());
    });
}

#[gpui::test]
fn named_colors_survive_import_edit_switch_and_restart(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(config.path().join("settings.json"));
    fs::write(store.path(), r#"{"theme":"light","terminal_theme":"dark","colors":{"global-light":{"keyword":123},"go-light":{"variable":456},"terminal-dark":{"ansi1":789}}}"#).unwrap();
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("test.icls");
    fs::write(&path, r#"<scheme name=" 海风 "><attributes><option name="DEFAULT_KEYWORD"><value><option name="FOREGROUND" value="123abc"/></value></option><option name="CONSOLE_RED_OUTPUT" baseAttributes="DEFAULT_KEYWORD"/></attributes></scheme>"#).unwrap();
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_resize(size(px(1400.), px(1200.)));
    win.simulate_keystrokes("cmd-,");
    for (section, scope, key, token, original) in [
        (
            "settings-editor",
            "global-light",
            "keyword",
            "color-token-0",
            123,
        ),
        (
            "settings-terminal",
            "terminal-dark",
            "ansi1",
            "color-token-3",
            789,
        ),
    ] {
        click(win, section);
        current(win, "color-current-自定义");
        import(&view, win, vec![path.clone()]);
        poll_until(&view, win, |s| s.settings.colors[scope][key] == 0x123abc);
        current(win, "color-current-海风");
        feedback(&view, win, "已导入 1 个配色方案", false);
        click(win, token);
        click(win, "color-hex");
        win.simulate_input("#009966");
        click(win, "apply-color");
        feedback(&view, win, "已更新配色", false);
        current(win, "color-current-自定义");
        assert_eq!(store.load().unwrap().colors[scope][key], 0x9966);
        click(win, "save-scheme");
        win.simulate_input("海风");
        win.simulate_keystrokes("enter");
        current(win, "scheme-name-error");
        win.simulate_keystrokes("escape");
        click(win, "save-scheme");
        win.simulate_input("  夜色  ");
        win.simulate_keystrokes("enter");
        current(win, "color-current-夜色");
        feedback(&view, win, "已保存配色「夜色」", false);
        open_picker(win);
        click(win, "color-theme-海风");
        feedback(&view, win, "已应用配色「海风」", false);
        assert_eq!(store.load().unwrap().colors[scope][key], 0x123abc);
        open_picker(win);
        win.simulate_keystrokes("home escape");
        current(win, "color-current-海风");
        open_picker(win);
        let button = win.debug_bounds("color-theme-picker").unwrap();
        win.simulate_click(button.origin - point(px(4.), px(4.)), Modifiers::default());
        win.run_until_parked();
        open_picker(win);
        click(win, "color-theme-夜色");
        let p = store.load().unwrap();
        assert_eq!(p.colors[scope][key], 0x9966);
        assert_eq!(p.colors["go-light"]["variable"], 456);
        if scope == "global-light" {
            assert_eq!(p.colors["terminal-dark"]["ansi1"], 789);
            win.update(|_, cx| {
                assert_eq!(
                    cx.theme()
                        .highlight_theme
                        .style
                        .syntax
                        .style("comment")
                        .unwrap()
                        .font_style,
                    Some(gpui::FontStyle::Italic)
                )
            });
        }
        open_picker(win);
        click(win, "color-theme-1");
        assert_eq!(store.load().unwrap().colors[scope][key], original);
        open_picker(win);
        click(win, "color-theme-夜色");
    }
    assert!(win.simulate_close());
    drop(source);
    let (_, win) = config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    for (section, scope, key) in [
        ("settings-editor", "global-light", "keyword"),
        ("settings-terminal", "terminal-dark", "ansi1"),
    ] {
        click(win, section);
        current(win, "color-current-夜色");
        open_picker(win);
        click(win, "color-remove-夜色");
        answer_dialog(win, "取消");
        current(win, "color-current-夜色");
        open_picker(win);
        click(win, "color-remove-夜色");
        answer_dialog(win, "删除");
        current(win, "color-current-自定义");
        assert_eq!(store.load().unwrap().colors[scope][key], 0x9966);
        open_picker(win);
        win.simulate_keystrokes("end enter");
        current(win, "color-current-海风");
        assert_eq!(store.load().unwrap().colors[scope][key], 0x123abc);
        click(win, "reset-palette");
        current(win, "color-current-默认");
        assert!(!store.load().unwrap().colors.contains_key(scope));
    }
}

#[gpui::test]
fn scheme_save_uses_pending_hex_and_keeps_errors_editable(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(config.path().join("settings.json"));
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-terminal");
    click(win, "terminal-appearance-1");
    click(win, "color-token-0");
    click(win, "apply-color");
    feedback(&view, win, "请输入六位十六进制颜色", true);
    click(win, "color-hex");
    win.simulate_input("#56789A");
    click(win, "save-scheme");
    click(win, "submit-dialog");
    current(win, "scheme-name-error");
    win.simulate_input("Lake");
    click(win, "submit-dialog");
    current(win, "color-current-Lake");
    assert_eq!(
        store.load().unwrap().colors["terminal-light"]["foreground"],
        0x56789a
    );
    click(win, "terminal-appearance-2");
    current(win, "color-current-默认");
    open_picker(win);
    click(win, "color-theme-Lake");
    let p = store.load().unwrap();
    assert_eq!(p.colors["terminal-light"], p.colors["terminal-dark"]);
    click(win, "terminal-appearance-1");
    fs::write(store.path(), "{bad").unwrap();
    click(win, "save-scheme");
    win.simulate_input("Other");
    win.simulate_keystrokes("enter");
    current(win, "scheme-name-error");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.form.read(cx).value().as_str(), "Other");
        assert!(!s.settings.color_schemes.terminal.contains_key("Other"));
    });
    assert_eq!(fs::read_to_string(store.path()).unwrap(), "{bad");
    click(win, "cancel-dialog");
    current(win, "color-current-Lake");
    click(win, "reset-palette");
    feedback(&view, win, "无法保存配色", true);
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).settings.colors["terminal-light"]["foreground"],
            0x56789a
        )
    });
}

#[gpui::test]
fn color_warnings_preserve_the_draft(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, win) = workspace(cx);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    click(win, "color-hex");
    win.simulate_input("#AB");
    click(win, "save-scheme");
    feedback(&view, win, "请输入六位十六进制颜色", true);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.test_picker = Some(Box::new(|_| anyhow::bail!("读取失败")));
        })
    });
    click(win, "import-icls");
    feedback(&view, win, "无法选择配色文件 · 读取失败", true);
    import(&view, win, vec![dir.path().join("missing.icls")]);
    poll_until(&view, win, |s| {
        s.toast.as_ref().is_some_and(|t| t.1.starts_with("已导入"))
    });
    feedback(&view, win, "已导入 0 个，1 个导入失败", true);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.color_input.read(cx).value().as_str(), "#AB");
        assert!(s.settings.color_schemes.editor.is_empty());
    });
}

#[gpui::test]
fn scheme_import_names_collisions_partial_colors_and_scroll(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("settings.json"));
    fs::write(
        store.path(),
        r#"{"theme":"light","colors":{"global-light":{"string":999}}}"#,
    )
    .unwrap();
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    let mut files = Vec::new();
    for i in 0..13 {
        let name = match i {
            0 | 1 => r#"name="Blue""#,
            _ => "",
        };
        let path = dir.path().join(format!("Sun-{i:02}.icls"));
        fs::write(&path,format!(r#"<scheme {name}><attributes><option name="DEFAULT_LOCAL_VARIABLE"><value><option name="FOREGROUND" value="{i:06X}"/></value></option></attributes></scheme>"#)).unwrap();
        files.push(path);
    }
    files.push(files[0].clone());
    files.push(dir.path().join("missing.icls"));
    import(&view, win, files);
    poll_until(&view, win, |s| s.settings.color_schemes.editor.len() == 13);
    current(win, "color-current-Blue");
    feedback(&view, win, "已导入 13 个，1 个导入失败", true);
    let p = store.load().unwrap();
    assert_eq!(p.colors["global-light"].len(), 1);
    assert_eq!(p.colors["global-light"]["variable"], 0);
    open_picker(win);
    click(win, "color-theme-Blue (2)");
    assert_eq!(store.load().unwrap().colors["global-light"]["variable"], 1);
    open_picker(win);
    let list = win.debug_bounds("color-theme-list").unwrap();
    let sample = win.debug_bounds("editor-sample").unwrap();
    assert!(list.size.height <= px(250.));
    win.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-520.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(list.contains(&win.debug_bounds("color-theme-Sun-12").unwrap().center()));
    assert_eq!(win.debug_bounds("editor-sample"), Some(sample));
    click(win, "color-theme-Sun-12");
    assert_eq!(store.load().unwrap().colors["global-light"]["variable"], 12);
    open_picker(win);
    win.simulate_keystrokes("home down enter");
    assert_eq!(store.load().unwrap().colors["global-light"]["string"], 999);
    current(win, "color-current-自定义");
}

#[gpui::test]
fn scheme_draft_cannot_leak_between_appearances(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-terminal");
    click(win, "terminal-appearance-1");
    click(win, "color-hex");
    win.simulate_input("#dd4422");
    click(win, "terminal-appearance-2");
    win.update(|_, cx| assert!(view.read(cx).color_input.read(cx).value().is_empty()));
}

#[gpui::test]
fn custom_scheme_rename_remove_and_named_links(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(config.path().join("settings.json"));
    fs::write(
        store.path(),
        r#"{
        "theme":"light", "terminal_theme":"light",
        "colors":{"global-light":{"constant":123},"terminal-light":{"foreground":456},
            "go-dark":{"constant":123},"terminal-dark":{"foreground":789}},
        "color_schemes":{"selected":{"go-dark":"共用","terminal-dark":"共用"},
            "editor":{"共用":{"constant":123}},"terminal":{"共用":{"foreground":789}}}
    }"#,
    )
    .unwrap();
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-editor");
    open_picker(win);
    assert!(win.debug_bounds("color-remove-默认").is_none());
    click(win, "color-rename-自定义");
    win.simulate_input("共用");
    win.simulate_keystrokes("enter");
    current(win, "scheme-name-error");
    win.simulate_keystrokes("escape");
    current(win, "color-current-自定义");
    open_picker(win);
    click(win, "color-rename-自定义");
    win.simulate_input("拂晓");
    win.simulate_keystrokes("enter");
    current(win, "color-current-拂晓");
    open_picker(win);
    assert!(store.load().unwrap().color_schemes.custom.is_empty());
    // The first choice after the default must now be the named palette.
    win.simulate_keystrokes("home down enter");
    current(win, "color-current-共用");
    open_picker(win);
    click(win, "color-rename-共用");
    win.simulate_input("晨光");
    click(win, "submit-dialog");
    current(win, "color-current-晨光");
    feedback(&view, win, "配色已重命名为「晨光」", false);
    let p = store.load().unwrap();
    for key in ["global-light", "go-dark"] {
        assert_eq!(p.color_schemes.selected[key], "晨光");
        assert_eq!(p.colors[key]["constant"], 123);
    }
    assert_eq!(p.color_schemes.selected["terminal-dark"], "共用");
    assert!(!p.color_schemes.editor.contains_key("共用"));
    click(win, "settings-terminal");
    click(win, "reset-palette");
    current(win, "color-current-默认");
    open_picker(win);
    click(win, "color-rename-自定义");
    win.simulate_input("拂晓");
    win.simulate_keystrokes("enter");
    current(win, "color-current-默认");
    open_picker(win);
    click(win, "color-theme-拂晓");
    assert_eq!(
        store.load().unwrap().colors["terminal-light"]["foreground"],
        456
    );
    open_picker(win);
    click(win, "color-remove-拂晓");
    answer_dialog(win, "删除");
    current(win, "color-current-自定义");
    open_picker(win);
    click(win, "color-remove-自定义");
    answer_dialog(win, "取消");
    current(win, "color-current-自定义");
    open_picker(win);
    click(win, "color-remove-自定义");
    answer_dialog(win, "删除");
    current(win, "color-current-默认");
    assert!(win.simulate_close());
    let (_, win) = config::configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-terminal");
    open_picker(win);
    assert!(win.debug_bounds("color-remove-自定义").is_none());
    win.simulate_keystrokes("escape");
    click(win, "settings-editor");
    current(win, "color-current-晨光");
    open_picker(win);
    click(win, "color-theme-拂晓");
    click(win, "color-token-0");
    click(win, "color-hex");
    win.simulate_input("123456");
    click(win, "apply-color");
    open_picker(win);
    click(win, "color-theme-晨光");
    open_picker(win);
    click(win, "color-remove-自定义");
    answer_dialog(win, "删除");
    current(win, "color-current-晨光");
    let p = store.load().unwrap();
    assert!(!p.colors.contains_key("terminal-light"));
    assert!(p.color_schemes.custom.is_empty());
    assert_eq!(p.colors["global-light"]["constant"], 123);
}

#[gpui::test]
fn custom_palette_drag_cancel_and_apply(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(config.path().join("settings.json"));
    fs::write(store.path(), r#"{"theme":"light","terminal_theme":"dark"}"#).unwrap();
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_resize(size(px(1400.), px(1200.)));
    win.simulate_keystrokes("cmd-,");
    for (section, scope, key, token) in [
        (
            "settings-editor",
            "global-light",
            "keyword",
            "color-token-0",
        ),
        (
            "settings-terminal",
            "terminal-dark",
            "ansi1",
            "color-token-3",
        ),
    ] {
        click(win, section);
        click(win, token);
        click(win, "color-hex");
        win.simulate_input("#123abc");
        click(win, "palette");
        click(win, "palette-hue");
        win.simulate_keystrokes("escape");
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.page == Page::Settings);
            assert_eq!(s.color_input.read(cx).value().as_str(), "#123abc");
        });
        click(win, "palette");
        click(win, "palette-hue");
        let field = win.debug_bounds("palette-field").unwrap();
        let left = gpui::MouseButton::Left;
        let mods = Modifiers::default();
        win.simulate_mouse_down(field.center(), left, mods);
        let end = point(field.right() + px(12.), field.center().y);
        win.simulate_mouse_move(end, Some(left), mods);
        win.simulate_mouse_up(end, left, mods);
        win.simulate_mouse_move(field.center(), None, mods);
        win.simulate_keystrokes("enter");
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.color_input.read(cx).value().as_str(), "#008080");
            assert!(!s.settings.colors.contains_key(scope));
        });
        click(win, "apply-color");
        assert_eq!(store.load().unwrap().colors[scope][key], 0x008080);
    }
}

#[gpui::test]
fn custom_accent_cancel_apply_and_restore(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(config.path().join("settings.json"));
    fs::write(store.path(), r#"{"theme":"light","accent":2}"#).unwrap();
    let (view, win) = config::configured_workspace(cx, store.clone());
    win.simulate_resize(size(px(820.), px(600.)));
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-appearance");
    click(win, "accent-picker");
    click(win, "palette-hue");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        assert_eq!(cx.theme().primary, gpui::Hsla::from(gpui::rgb(0x087e75)));
        assert!(view.read(cx).page == Page::Settings);
    });
    click(win, "accent-picker");
    click(win, "palette-hue");
    click(win, "palette-field");
    click(win, "finish-color");
    win.update(|_, cx| {
        assert_eq!(cx.theme().primary, gpui::Hsla::from(gpui::rgb(0x408080)));
        assert!(view.read(cx).color_input.read(cx).value().is_empty());
    });
    let json: serde_json::Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(json["custom_accent"], 0x408080);
    click(win, "accent-picker");
    let field = win.debug_bounds("palette-field").unwrap();
    win.simulate_click(field.origin + point(px(1.), px(1.)), Modifiers::default());
    win.simulate_keystrokes("enter");
    win.update(|_, cx| assert!(cx.theme().primary_foreground.l < 0.2));
    click(win, "accent-2");
    win.update(|_, cx| assert_eq!(cx.theme().primary, gpui::Hsla::from(gpui::rgb(0x087e75))));
    click(win, "accent-0");
    assert_eq!(store.load().unwrap().accent, 0);
}
