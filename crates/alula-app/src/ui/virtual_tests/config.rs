use super::*;
use std::{fs, path::Path};

#[cfg(unix)]
#[path = "../../../../../tests/support/config_server.rs"]
mod config_server;

pub(super) fn configured_workspace(
    cx: &mut TestAppContext,
    store: alula_platform::SettingsStore,
) -> (gpui::Entity<Workspace>, &mut gpui::VisualTestContext) {
    cx.update(gpui_component::init);
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Workspace::with_store(None, Some(store), w, cx));
        v.read(cx).focus_handle(cx).focus(w);
        view = Some(v.clone());
        Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn about_changelog_opens_in_app_and_github_in_browser(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.ui_size = 19;
            s.apply_theme(w, cx);
        })
    });
    win.simulate_keystrokes("cmd-,");
    for query in [
        alula_platform::i18n::tr("更新日志"),
        "GitHub",
        "maboorun/alula",
    ] {
        win.simulate_keystrokes("cmd-f");
        win.simulate_input(query);
        win.run_until_parked();
        click(win, "find-about");
        win.update(|_, cx| assert!(view.read(cx).settings_query.read(cx).value().is_empty()));
    }
    let [check, automatic, github, changelog, license] = [
        "check-updates",
        "auto-check-updates",
        "about-github",
        "about-changelog",
        "about-license",
    ]
    .map(|id| win.debug_bounds(id).unwrap());
    let card = win.debug_bounds("about-details").unwrap();
    assert!(check.bottom() <= automatic.top() && license.bottom() <= card.bottom());
    assert!(card.bottom() <= win.debug_bounds("settings-content").unwrap().bottom());
    assert!(automatic.bottom() <= github.top() && github.bottom() < changelog.top());
    assert!(changelog.bottom() <= license.top());
    assert_eq!(github.right(), changelog.right());
    assert!(github.size.width > changelog.size.width);
    for link in [github, changelog] {
        assert!(link.left() >= license.left() && link.right() <= license.right());
        assert!(link.size.width < card.size.width / 3.);
    }
    click(win, "about-changelog");
    poll_until(&view, win, |s| s.changelog.selected().is_some());
    win.update(|_, cx| {
        let log = &view.read(cx).changelog;
        assert!(log.active() && log.is_open());
        assert_eq!(log.selected(), Some("0.4.9"));
    });
    let versions = win.debug_bounds("changelog-version-list").unwrap();
    assert!(versions.right() <= win.debug_bounds("changelog-detail").unwrap().left());
    assert!(win.debug_bounds("changelog-refresh").is_some());
    click(win, "changelog-version-1");
    win.update(|_, cx| assert_eq!(view.read(cx).changelog.selected(), Some("0.4.8")));
    click(win, "changelog-close");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.changelog.is_open() && s.page == Page::Settings);
        assert_eq!(s.settings_section, crate::ui::settings::Section::About);
    });
    assert!(win.opened_url().is_none());
    click(win, "about-github");
    win.run_until_parked();
    assert_eq!(
        win.opened_url().as_deref(),
        Some("https://github.com/maboo-run/Alula")
    );
    assert!(win.debug_bounds("update-notice").is_none());
    assert!(!win.did_prompt_for_new_path());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.updates.busy() && !s.settings.auto_check_updates);
    });
}

#[gpui::test]
fn changelog_tab_keeps_version_and_returns_to_ssh_on_close(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.dispatch_action(crate::ui::OpenSsh);
    let ssh = win.update(|_, cx| view.read(cx).current_ssh().unwrap().clone());
    click(win, "settings");
    click(win, "settings-about");
    click(win, "about-changelog");
    poll_until(&view, win, |s| s.changelog.selected().is_some());
    click(win, "changelog-version-1");
    click(win, "ssh-project-tab-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.changelog.active() && s.changelog.is_open());
        assert_eq!(s.current_ssh(), Some(&ssh));
    });
    click(win, "changelog-tab");
    win.update(|_, cx| {
        let log = &view.read(cx).changelog;
        assert!(log.active());
        assert_eq!(log.selected(), Some("0.4.8"));
    });
    win.simulate_keystrokes("cmd-w");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.changelog.is_open());
        assert_eq!(s.current_ssh(), Some(&ssh));
    });
    assert!(win.opened_url().is_none());
}

#[gpui::test]
fn about_updates_manual_check_and_saved_opt_in(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = configured_workspace(cx, store.clone());
    win.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    win.run_until_parked();
    assert!(win.debug_bounds("update-notice").is_none());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-about");
    click(win, "copy-build");
    win.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            concat!("Alula ", env!("CARGO_PKG_VERSION"))
        )
    });
    click(win, "check-updates");
    win.run_until_parked();
    assert!(win.debug_bounds("update-notice").is_some());
    click(win, "release-page");
    assert_eq!(
        win.opened_url().as_deref(),
        Some("https://github.com/maboo-run/Alula/releases/tag/v99.0.0")
    );
    assert!(!win.did_prompt_for_new_path());
    if cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(any(target_os = "linux", windows), target_arch = "x86_64")
    )) {
        click(win, "download-update");
        assert!(win.did_prompt_for_new_path());
        win.simulate_new_path_selection(|_| None);
        poll_until(&view, win, |s| !s.updates.busy());
    } else {
        assert!(win.debug_bounds("download-update").is_none());
    }
    click(win, "auto-check-updates");
    win.run_until_parked();
    assert!(store.load().unwrap().auto_check_updates);
    assert!(win.simulate_close());

    let (reopened, win) = configured_workspace(cx, store.clone());
    win.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    win.run_until_parked();
    assert!(win.debug_bounds("update-notice").is_some());
    assert!(!win.did_prompt_for_new_path());
    click(win, "dismiss-update");
    win.run_until_parked();
    // The virtual platform retains old selector bounds after a frame.
    win.update(|_, cx| {
        reopened.update(cx, |s, cx| {
            assert!(s.update_notice(false, cx).is_none());
            assert!(s.update_notice(true, cx).is_some());
        })
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-about");
    assert!(win.debug_bounds("update-notice").is_some());
    click(win, "auto-check-updates");
    assert!(!store.load().unwrap().auto_check_updates);
}

#[gpui::test]
fn user_language_config_creation_reload_and_toggle(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let user = temp.path().join("user");
    let config = user.join("languages.json");
    let store = alula_platform::SettingsStore::new(user.join("settings.json"));
    let (view, cx) = configured_workspace(cx, store);
    let repo = test_repo(&view, cx);
    fs::write(
        repo.path().join("languages.json"),
        r#"{"languages":[{"id":"bad","extensions":["evil"],"command":"bad"}]}"#,
    )
    .unwrap();
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    reveal_tool(cx, "custom-languages");
    click(cx, "custom-languages");
    reveal_tool(cx, "create-language-config");
    click(cx, "create-language-config");
    assert!(config.is_file());
    assert!(cx.debug_bounds("reveal-language-config").is_some());
    fs::write(
        &config,
        r#"{"languages":[{"id":"lua","extensions":["lua"],"command":"lua-language-server"}]}"#,
    )
    .unwrap();
    click(cx, "reload-language-config");
    assert!(cx.debug_bounds("custom-language-lua").is_some());
    cx.update(|_, cx| assert!(view.read(cx).server.is_none()));
    reveal_tool(cx, "custom-languages");
    click(cx, "custom-languages");
    reveal_tool(cx, "lsp-language-lua");
    click(cx, "custom-languages");
    reveal_tool(cx, "lsp-enabled");
    click(cx, "lsp-enabled");
    cx.update(|_, cx| {
        let client = view.read(cx).server.as_ref().unwrap();
        assert_eq!(
            client.config().language_for(Path::new("main.lua")),
            Some("lua")
        );
        assert_eq!(client.config().language_for(Path::new("main.evil")), None);
    });
    fs::write(&config, "{").unwrap();
    reveal_tool(cx, "reload-language-config");
    click(cx, "reload-language-config");
    assert!(cx.debug_bounds("language-config-error").is_some());
    cx.update(|_, cx| assert!(view.read(cx).server.as_ref().unwrap().config().is_empty()));
    reveal_tool(cx, "lsp-enabled");
    click(cx, "lsp-enabled");
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    reveal_tool(cx, "language-config-error");
    let fixed = r#"{"languages":[{"id":"elm","extensions":["elm"],"command":"elm-language-server","args":["--stdio"]}]}"#;
    fs::write(&config, fixed).unwrap();
    click(cx, "reload-language-config");
    assert!(cx.debug_bounds("custom-language-elm").is_some());
    assert_eq!(fs::read_to_string(config).unwrap(), fixed);
}

#[cfg(unix)]
#[gpui::test]
fn custom_language_opens_sdk_source_from_reader(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (server, sdk) = config_server::install(&root);
    fs::write(
        root.join("languages.json"),
        config_server::settings(&server, &sdk),
    )
    .unwrap();
    let store = alula_platform::SettingsStore::new(root.join("settings.json"));
    store
        .save(&alula_platform::Settings {
            lsp_enabled: true,
            ..Default::default()
        })
        .unwrap();
    let (view, cx) = configured_workspace(cx, store);
    let repo = root.join("repo");
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    fs::write(repo.join("app.LUA"), "render()").unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(repo, cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == "render()");
    let position = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        assert_eq!(s.server.as_ref().unwrap().status(), "等待首次导航");
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(2..2, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        position,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    let path = sdk.join("src/lib.lua");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.selected.as_ref() == Some(&path)
    });
    cx.simulate_keystrokes("cmd-e");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.can_edit_source() && !s.tools.editing);
        assert_eq!(s.content, "func render()");
        assert_eq!(s.reader.read(cx).cursor(), 5);
        assert_eq!(s.reading.sources[&path].git_path(), None);
    });
}

#[gpui::test]
fn toggle_edit_shortcut_markdown_and_source(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    let note = dir.path().join("note.md");
    fs::write(&note, "# Note").unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.rendered.is_some());
    cx.simulate_keystrokes("cmd-e");
    cx.run_until_parked();
    assert!(cx.debug_bounds("markdown-live").is_some());
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input(" 草稿");
    cx.run_until_parked();
    // The test window was resized after creation. Reopening uses the saved panel width.
    let saved = cx.update(|_, cx| view.read(cx).settings.sidebar_width);
    let mut full_width = None;
    for collapsed in [true, false, true, false] {
        cx.simulate_keystrokes("cmd-1");
        cx.run_until_parked();
        let current = cx.debug_bounds("file-tabs").unwrap().size.width;
        if collapsed {
            assert_eq!(*full_width.get_or_insert(current), current);
        } else {
            assert_eq!(current + px(saved), full_width.unwrap());
        }
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.settings.sidebar_collapsed, collapsed);
            assert!(s.tools.editing && s.tools.modified);
            assert_eq!(s.reader.read(cx).value().as_str(), "# Note 草稿");
        });
    }
    cx.simulate_keystrokes("cmd-e cmd-e");
    assert!(has_dialog(cx));
    answer_dialog(cx, "取消");
    cx.run_until_parked();
    assert!(!has_dialog(cx));
    cx.update(|_, cx| assert!(view.read(cx).tools.editing));
    assert_eq!(fs::read_to_string(&note).unwrap(), "# Note");
    cx.simulate_keystrokes("cmd-e");
    answer_dialog(cx, "保存并锁定");
    poll_until(&view, cx, |s| {
        !s.tools.editing && !s.tools.modified && !s.busy
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), "# Note 草稿");
    click(cx, "markdown-toggle");
    cx.simulate_keystrokes("cmd-e");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.rendered.is_none() && s.tools.editing);
    });
    cx.simulate_keystrokes("cmd-e");
    cx.update(|_, cx| assert!(!view.read(cx).tools.editing));
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let original = fs::read_to_string(dir.path().join("a.go")).unwrap();
    cx.simulate_keystrokes("cmd-f cmd-e");
    cx.update(|_, cx| assert!(!view.read(cx).tools.editing));
    cx.simulate_keystrokes("escape cmd-e");
    cx.simulate_input("// discard");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-e");
    answer_dialog(cx, "放弃修改");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.editing && !s.tools.modified);
        assert_eq!(s.reader.read(cx).value().as_str(), original);
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn alula_window_menu_tracks_the_active_project(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let first = test_repo(&view, win);
    let second = test_repo(&view, win);
    let one = first.path().canonicalize().unwrap();
    let two = second.path().canonicalize().unwrap();
    let title = |root: &Path| format!("{} — Alula", root.file_name().unwrap().to_string_lossy());
    assert_eq!(win.window_title(), Some(title(&two)));
    click(win, "project-label-0");
    poll_until(&view, win, |s| !s.busy && s.root.as_ref() == Some(&one));
    assert_eq!(win.window_title(), Some(title(&one)));
    click(win, "close-project-0");
    poll_until(&view, win, |s| !s.busy && s.root.as_ref() == Some(&two));
    assert_eq!(win.window_title(), Some(title(&two)));
    click(win, "close-project-0");
    assert_eq!(win.window_title().as_deref(), Some("Alula"));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn alula_window_menu_survives_shortcut_changes(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let check_menu = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| {
            let menus = crate::application_menus(&view.read(cx).shortcut_runtime);
            let names: Vec<_> = menus.iter().map(|m| m.name.as_ref()).collect();
            assert_eq!(names, ["Alula", "文件", "导航", "窗口"]);
        });
    };
    check_menu(win);
    for expected in [true, false] {
        win.simulate_keystrokes("ctrl-cmd-f");
        win.update(|w, _| assert_eq!(w.is_fullscreen(), expected));
    }
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-keys");
    click(win, "shortcut-query");
    win.simulate_input("全屏");
    win.run_until_parked();
    click(win, "shortcut-fullscreen");
    win.simulate_keystrokes("cmd-m");
    click(win, "save-shortcut");
    check_menu(win);
    win.simulate_keystrokes("escape ctrl-cmd-f");
    win.update(|w, _| assert!(!w.is_fullscreen()));
    for expected in [true, false] {
        win.simulate_keystrokes("cmd-m");
        win.update(|w, _| assert_eq!(w.is_fullscreen(), expected));
    }
    win.simulate_keystrokes("cmd-,");
    click(win, "reset-shortcut-fullscreen");
    check_menu(win);
    win.simulate_keystrokes("escape ctrl-cmd-f");
    win.update(|w, _| assert!(w.is_fullscreen()));
}

#[gpui::test]
fn toggle_edit_shortcut_settings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = configured_workspace(cx, store.clone());
    let _repo = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-keys");
    click(win, "shortcut-query");
    win.simulate_input("只读");
    win.run_until_parked();
    click(win, "shortcut-toggleEdit");
    win.simulate_keystrokes("alt-cmd-e");
    click(win, "save-shortcut");
    click(win, "secondary-toggleEdit");
    win.simulate_keystrokes("ctrl-cmd-e");
    click(win, "save-shortcut");
    assert_eq!(store.load().unwrap().shortcuts["toggleEdit"], "alt-cmd-e");
    win.simulate_keystrokes("escape cmd-e");
    win.update(|_, cx| assert!(!view.read(cx).tools.editing));
    win.simulate_keystrokes("alt-cmd-e");
    win.update(|_, cx| assert!(view.read(cx).tools.editing));
    win.simulate_keystrokes("ctrl-cmd-e");
    win.update(|_, cx| assert!(!view.read(cx).tools.editing));
    win.simulate_keystrokes("cmd-,");
    click(win, "shortcut-toggleEdit");
    click(win, "unbind-shortcut");
    win.simulate_keystrokes("escape alt-cmd-e");
    win.update(|_, cx| assert!(!view.read(cx).tools.editing));
    win.simulate_keystrokes("cmd-,");
    click(win, "reset-shortcut-toggleEdit");
    win.simulate_keystrokes("escape cmd-e");
    win.update(|_, cx| assert!(view.read(cx).tools.editing));
    assert!(!store.load().unwrap().shortcuts.contains_key("toggleEdit"));
}

fn scroll_tools(cx: &mut gpui::VisualTestContext, delta: f32) {
    let pane = cx.debug_bounds("settings-content").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
}

pub(super) fn reveal_tool(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let pane = cx.debug_bounds("settings-content").unwrap();
    let row = cx.debug_bounds(id).unwrap();
    if row.top() < pane.top() || row.bottom() > pane.bottom() {
        scroll_tools(cx, f32::from(pane.center().y - row.center().y));
    }
    let visible = cx.debug_bounds(id).unwrap();
    assert!(
        visible.top() >= pane.top() && visible.bottom() <= pane.bottom(),
        "{id} {visible:?} {pane:?}"
    );
}

// TestPlatform retains old selectors. Always measure the current entry
// (collapsed or expanded) instead of checking for an absent input.
fn expanded(cx: &mut gpui::VisualTestContext, row: &'static str, toggle: &'static str) -> bool {
    let button = cx.debug_bounds(toggle).unwrap();
    cx.debug_bounds(row).unwrap().bottom() > button.bottom() + button.size.height
}

pub(super) fn expand_server(
    cx: &mut gpui::VisualTestContext,
    row: &'static str,
    toggle: &'static str,
) {
    if !expanded(cx, row, toggle) {
        reveal_tool(cx, toggle);
        click(cx, toggle);
        cx.run_until_parked();
        let pane = cx.debug_bounds("settings-content").unwrap();
        let entry = cx.debug_bounds(row).unwrap();
        assert!(
            entry.top() >= pane.top() && entry.bottom() <= pane.bottom(),
            "{row} {entry:?} {pane:?}"
        );
    }
    assert!(expanded(cx, row, toggle), "{row}");
    reveal_tool(cx, row);
}

#[gpui::test]
fn lsp_options_stay_single_line_in_settings_and_search(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    let check_rows = |win: &mut gpui::VisualTestContext| {
        for (above, below) in [
            ("lsp-enabled", "lsp-preload"),
            ("lsp-memory-number", "lsp-file-number"),
            ("lsp-file-number", "lsp-timeout-number"),
        ] {
            let top = win.debug_bounds(above).unwrap();
            let bottom = win.debug_bounds(below).unwrap();
            assert!(
                top.bottom() <= bottom.top() && bottom.center().y - top.center().y <= px(50.),
                "{above} {top:?} {below} {bottom:?}"
            );
        }
    };
    for width in [1440., 820.] {
        win.simulate_resize(size(px(width), px(900.)));
        win.run_until_parked();
        let last = win.debug_bounds("lsp-entry-11").unwrap();
        let header = win.debug_bounds("languages-advanced").unwrap();
        assert!(header.top() >= last.bottom() && header.top() - last.bottom() <= px(24.));
        click(win, "lsp-enabled");
        click(win, "lsp-languages-none");
        click(win, "lsp-languages-all");
        assert_eq!(win.debug_bounds("languages-advanced").unwrap(), header);
        let custom_top = win.debug_bounds("custom-languages").unwrap().top();
        reveal_tool(win, "languages-advanced");
        click(win, "languages-advanced");
        win.run_until_parked();
        check_rows(win);
        let first = win.debug_bounds("lsp-memory-number").unwrap();
        let last = win.debug_bounds("lsp-timeout-number").unwrap();
        let pane = win.debug_bounds("settings-content").unwrap();
        assert!(first.top() >= pane.top() && last.bottom() <= pane.bottom());
        click(win, "languages-advanced");
        scroll_tools(win, 9999.);
        assert_eq!(
            win.debug_bounds("custom-languages").unwrap().top(),
            custom_top
        );
    }
    click(win, "lsp-assistance");
    win.update(|_, cx| assert!(!view.read(cx).settings.lsp_assistance));
    click(win, "lsp-assistance");
    win.update(|_, cx| assert!(view.read(cx).settings.lsp_assistance));
    let old = win.update(|_, cx| view.read(cx).settings.lsp_preload);
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("lsp-");
    win.run_until_parked();
    check_rows(win);
    assert!(win.debug_bounds("lsp-memory-number").unwrap().top() < px(400.));
    click(win, "lsp-preload");
    win.update(|_, cx| assert_ne!(view.read(cx).settings.lsp_preload, old));
    click(win, "settings-general");
    click(win, "settings-languages");
    click(win, "lsp-preload");
    win.update(|_, cx| assert_eq!(view.read(cx).settings.lsp_preload, old));
}

#[gpui::test]
fn lsp_language_rows_align_and_edit_without_changing_selection(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    fs::write(
        store.path(),
        r#"{"lsp_enabled":true,"lsp_languages":["javascript","typescript","vue"]}"#,
    )
    .unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    poll_until(&view, win, |s| s.go.detected.is_some());
    for width in [1440., 820.] {
        win.simulate_resize(size(px(width), px(900.)));
        win.run_until_parked();
        let pane = win.debug_bounds("settings-content").unwrap();
        let first = win.debug_bounds("lsp-language-go").unwrap();
        let last = win.debug_bounds("lsp-language-vue").unwrap();
        assert!(
            last.top() > first.bottom()
                && last.left() == first.left()
                && pane.contains(&last.center())
        );
        let toggle = win.debug_bounds("lsp-command-11").unwrap();
        let sdk = win.debug_bounds("sdk-summary-vue").unwrap();
        let label = win.debug_bounds("language-name-vue").unwrap();
        let state = win.debug_bounds("lsp-state-11").unwrap();
        assert_eq!(
            toggle.right(),
            win.debug_bounds("lsp-command-3").unwrap().right()
        );
        assert_eq!(
            sdk.left(),
            win.debug_bounds("sdk-summary-go").unwrap().left()
        );
        assert_eq!(
            sdk.left(),
            win.debug_bounds("languages-sdk-heading").unwrap().left()
        );
        assert_eq!(
            last.center().x,
            win.debug_bounds("languages-lsp-heading")
                .unwrap()
                .center()
                .x
        );
        if width > 1000. {
            let program = win.debug_bounds("lsp-program-11").unwrap();
            assert!(sdk.right() <= program.left() && program.right() <= state.left());
        }
        assert!(
            label.right() <= sdk.left()
                && sdk.right() <= state.left()
                && state.right() <= last.left()
                && last.right() <= toggle.left()
                && toggle.right() <= pane.right()
        );
        assert!(win.debug_bounds("lsp-count-3-9").is_some());
        assert!(
            win.debug_bounds("sdk-input-3").is_none() && win.debug_bounds("sdk-input-11").is_none()
        );
        win.simulate_click(
            point(last.right() + px(4.), last.center().y),
            Modifiers::default(),
        );
        assert!(
            win.debug_bounds("lsp-count-3-9").is_some()
                && win.debug_bounds("sdk-input-11").is_none()
        );
    }
    expand_server(win, "lsp-entry-11", "lsp-command-11");
    click(win, "sdk-input-11");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("/no/such/server --stdio");
    assert!(win.debug_bounds("lsp-draft-vue").is_some());
    // The compact groups now fit at 900 px. Exercise wheel scrolling in a
    // shorter viewport while the Vue editor itself still fits on screen.
    win.simulate_resize(size(px(820.), px(820.)));
    win.run_until_parked();
    assert!(
        win.debug_bounds("settings-column").unwrap().size.height
            > win.debug_bounds("settings-content").unwrap().size.height
    );
    let before = win.debug_bounds("lsp-entry-11").unwrap();
    assert!(before.bottom() - win.debug_bounds("sdk-input-11").unwrap().bottom() <= px(16.));
    scroll_tools(win, -140.);
    assert!(win.debug_bounds("lsp-entry-11").unwrap().top() < before.top());
    scroll_tools(win, 9999.);
    assert_eq!(
        win.debug_bounds("lsp-entry-11").unwrap().top(),
        before.top()
    );
    reveal_tool(win, "lsp-command-11");
    click(win, "lsp-command-11");
    win.run_until_parked();
    assert!(!expanded(win, "lsp-entry-11", "lsp-command-11"));
    reveal_tool(win, "language-name-go");
    click(win, "language-name-go");
    win.run_until_parked();
    assert!(expanded(win, "lsp-entry-3", "lsp-command-3"));
    assert!(win.debug_bounds("lsp-count-3-9").is_some());
    click(win, "settings-general");
    click(win, "settings-languages");
    expand_server(win, "lsp-entry-11", "lsp-command-11");
    assert!(!expanded(win, "lsp-entry-3", "lsp-command-3"));
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).go.inputs[11].read(cx).value().as_ref(),
            "/no/such/server --stdio"
        )
    });
    click(win, "sdk-input-11");
    win.simulate_keystrokes("enter");
    assert!(win.debug_bounds("sdk-error-11").is_some());
    click(win, "sdk-reset-11");
    poll_until(&view, win, |s| s.go.detected.is_some());
    win.update(|_, cx| {
        let tools = &view.read(cx).go;
        assert!(tools.error.is_none());
        assert_ne!(
            tools.inputs[11].read(cx).value().as_ref(),
            "/no/such/server --stdio"
        );
    });
    click(win, "lsp-language-vue");
    assert!(
        win.debug_bounds("lsp-count-2-9").is_some()
            && expanded(win, "lsp-entry-11", "lsp-command-11")
    );
    click(win, "lsp-language-vue");
    click(win, "lsp-command-11");
    assert!(win.debug_bounds("lsp-count-3-9").is_some());
    let saved = store.load().unwrap();
    assert!(saved.lsp_commands.is_empty());
    assert_eq!(saved.lsp_languages.unwrap().len(), 3);
    assert!(win.simulate_close());
    let (_, win) = configured_workspace(cx, store);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    assert!(
        win.debug_bounds("lsp-count-3-9").is_some() && win.debug_bounds("sdk-input-11").is_none()
    );
}

#[gpui::test]
fn lsp_language_selection_persists_and_only_uses_checked_languages(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    fs::write(store.path(), r#"{"lsp_enabled":true}"#).unwrap();
    fs::write(
        tmp.path().join("languages.json"),
        r#"{"languages":[{"id":"lua","extensions":["lua"],"command":"lua-language-server"}]}"#,
    )
    .unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    let original = win.update(|_, cx| view.read(cx).server.clone().unwrap());
    click(win, "lsp-languages-none");
    click(win, "lsp-language-vue");
    click(win, "lsp-language-javascript");
    click(win, "lsp-language-javascript");
    reveal_tool(win, "lsp-language-lua");
    click(win, "lsp-language-lua");
    let selected = || {
        serde_json::from_slice::<serde_json::Value>(&fs::read(store.path()).unwrap()).unwrap()["lsp_languages"].clone()
    };
    assert_eq!(selected(), serde_json::json!(["lua", "vue"]));
    win.update(|_, cx| {
        let current = view.read(cx).server.as_ref().unwrap();
        assert!(!Arc::ptr_eq(&original, current));
        assert!(current.process_id().is_none());
    });
    click(win, "lsp-enabled");
    win.update(|_, cx| assert!(view.read(cx).server.is_none()));
    click(win, "lsp-enabled");
    win.simulate_keystrokes("escape");
    assert!(win.simulate_close());
    let (_, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    win.simulate_resize(size(px(820.), px(750.)));
    win.run_until_parked();
    let pane = win.debug_bounds("settings-content").unwrap();
    for key in ["lsp-language-vue", "lsp-language-go", "lsp-language-lua"] {
        let b = win.debug_bounds(key).unwrap();
        assert!(b.right() <= pane.right() && b.left() >= pane.left());
    }
    reveal_tool(win, "lsp-language-lua");
    click(win, "lsp-language-lua");
    assert_eq!(selected(), serde_json::json!(["vue"]));
    reveal_tool(win, "lsp-languages-all");
    click(win, "lsp-languages-all");
    assert_eq!(selected(), serde_json::Value::Null);
}

#[gpui::test]
fn lsp_browse_controls_fit_every_server_and_sdk(cx: &mut TestAppContext) {
    let (_, cx) = workspace(cx);
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    for width in [1400., 820.] {
        cx.simulate_resize(size(px(width), px(750.)));
        cx.run_until_parked();
        let pane = cx.debug_bounds("settings-content").unwrap();
        macro_rules! controls {
            ($i:literal) => {
                (
                    concat!("sdk-input-", $i),
                    concat!("sdk-browse-", $i),
                    concat!("sdk-apply-", $i),
                    concat!("sdk-reset-", $i),
                )
            };
        }
        macro_rules! row {
            ($i:literal, $($sdk:literal),+) => {
                (concat!("lsp-entry-", $i), concat!("lsp-command-", $i),
                 &[$(controls!($sdk),)+ controls!($i)][..])
            };
        }
        let rows = [
            row!(3, 0, 1, 2),
            row!(4, 16),
            row!(5, 12),
            row!(6, 15),
            row!(7, 17),
            row!(8, 17),
            row!(9, 13),
            row!(10, 14),
            row!(11, 17),
        ];
        assert_eq!(rows.len(), alula_code::navigation::lsp::SERVERS.len());
        for (entry, toggle, fields) in rows {
            expand_server(cx, entry, toggle);
            let mut bottom = cx.debug_bounds(toggle).unwrap().bottom();
            let mut left = None;
            for &(field, id, confirm, restore) in fields {
                let input = cx.debug_bounds(field).unwrap();
                let browse = cx.debug_bounds(id).unwrap();
                let apply = cx.debug_bounds(confirm).unwrap();
                let reset = cx.debug_bounds(restore).unwrap();
                assert!(
                    input.top() >= bottom
                        && input.bottom() <= cx.debug_bounds(entry).unwrap().bottom(),
                    "{field} {entry}"
                );
                assert_eq!(input.left(), *left.get_or_insert(input.left()));
                assert!(pane.contains(&browse.center()), "{id} {browse:?} {pane:?}");
                assert!(input.size.width > px(70.) && input.right() <= browse.left());
                assert!(
                    browse.right() <= apply.left()
                        && apply.right() <= reset.left()
                        && reset.right() <= pane.right()
                );
                bottom = input.bottom();
            }
        }
        scroll_tools(cx, 9999.);
    }
}

// GPUI TestPlatform has no existing-file dialog. Inject just its response,
// exercising the same button, selection options, async result and form events.
#[cfg(unix)]
fn pick_tool(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
    id: &'static str,
    kinds: (bool, bool),
    selection: anyhow::Result<Option<&Path>>,
) {
    let result = selection.map(|p| p.map(|p| vec![p.to_owned()]));
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.test_picker = Some(Box::new(move |opts| {
                assert_eq!(
                    (opts.files, opts.directories, opts.multiple),
                    (kinds.0, kinds.1, false)
                );
                result
            }));
        })
    });
    click(cx, id);
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx).test_picker.is_none(),
            "button {id} did not request a path"
        )
    });
}

#[cfg(unix)]
fn fake_tool(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[gpui::test]
fn languages_keep_existing_settings_and_share_only_the_node_sdk(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = alula_platform::SettingsStore::new(root.join("settings.json"));
    let old = root.join("node-old");
    let new = root.join("node-next");
    for (sdk, major) in [(&old, 20), (&new, 22)] {
        fs::create_dir_all(sdk.join("include/node")).unwrap();
        fs::write(sdk.join("include/node/node_version.h"),format!("#define NODE_MAJOR_VERSION {major}\n#define NODE_MINOR_VERSION 2\n#define NODE_PATCH_VERSION 3")).unwrap();
        fs::create_dir_all(sdk.join("bin")).unwrap();
        fake_tool(&sdk.join("bin/node"));
    }
    let go = root.join("go");
    fs::create_dir_all(go.join("src/runtime")).unwrap();
    fs::write(go.join("VERSION"), "go1.23.4\ntime 2024-12-01\n").unwrap();
    let cache = go.join("pkg/mod");
    fs::create_dir_all(&cache).unwrap();
    let commands = serde_json::json!({
        "vue": "/missing/vue --stdio", "typescript": "/missing/ts --log",
        "javascript": "/missing/js --stdio", "go": "/missing/gopls"
    });
    let original = serde_json::json!({
        "go_root": go, "go_path": go, "go_mod_cache": cache,
        "sdk_roots": {"node": old, "python": root.join("other")},
        "lsp_enabled": false, "lsp_preload": false, "lsp_languages": ["vue"],
        "lsp_memory_mib": 1536, "lsp_file_mib": 6, "lsp_timeout": 25,
        "lsp_commands": commands
    });
    fs::write(store.path(), original.to_string()).unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    assert!(
        win.debug_bounds("settings-sdk").is_none() && win.debug_bounds("settings-lsp").is_none()
    );
    click(win, "settings-languages");
    poll_until(&view, win, |s| s.go.detected.is_some());
    assert!(win.debug_bounds("lsp-memory-number").is_none());
    assert!(win.debug_bounds("reload-language-config").is_none());
    expand_server(win, "lsp-entry-3", "lsp-command-3");
    let input = |win: &mut gpui::VisualTestContext, i: usize| {
        win.update(|_, cx| view.read(cx).go.inputs[i].read(cx).value().to_string())
    };
    for (i, path) in [(0, &go), (1, &go), (2, &cache)] {
        assert_eq!(input(win, i), path.to_string_lossy());
    }
    assert_eq!(
        fs::read_to_string(store.path()).unwrap(),
        original.to_string()
    );
    expand_server(win, "lsp-entry-11", "lsp-command-11");
    win.update(|_, cx| {
        let detected = &view.read(cx).go.installations;
        assert_eq!(detected[&17].version.as_deref(), Some("20.2.3"));
        assert_eq!(detected[&0].version.as_deref(), Some("1.23.4"));
    });
    assert_eq!(input(win, 17), old.to_string_lossy());
    assert_eq!(input(win, 11), commands["vue"]);
    click(win, "sdk-input-17");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(new.to_str().unwrap());
    expand_server(win, "lsp-entry-7", "lsp-command-7");
    assert_eq!(input(win, 17), new.to_string_lossy());
    assert_eq!(input(win, 7), commands["typescript"]);
    click(win, "sdk-input-17");
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| s.go.detected.is_some());
    expand_server(win, "lsp-entry-8", "lsp-command-8");
    assert_eq!(input(win, 17), new.to_string_lossy());
    assert_eq!(input(win, 8), commands["javascript"]);
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).go.installations[&17].version.as_deref(),
            Some("22.2.3")
        )
    });
    click(win, "lsp-language-javascript");
    win.update(|_, cx| assert!(view.read(cx).server.is_none()));
    let saved = serde_json::to_value(store.load().unwrap()).unwrap();
    for (key, value) in original.as_object().unwrap() {
        if !matches!(key.as_str(), "lsp_languages" | "sdk_roots") {
            assert_eq!(saved[key], *value, "{key}");
        }
    }
    assert_eq!(
        saved["lsp_languages"],
        serde_json::json!(["javascript", "vue"])
    );
    assert_eq!(saved["sdk_roots"]["node"], serde_json::json!(new));
    assert_eq!(
        saved["sdk_roots"]["python"],
        original["sdk_roots"]["python"]
    );
    assert!(win.simulate_close());
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-, cmd-f");
    win.simulate_input("Vue SDK");
    click(win, "find-languages");
    poll_until(&view, win, |s| s.go.detected.is_some());
    expand_server(win, "lsp-entry-11", "lsp-command-11");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).go.inputs[17].read(cx).value().as_ref(),
            new.to_str().unwrap()
        )
    });
    click(win, "sdk-reset-17");
    let saved = store.load().unwrap();
    assert!(!saved.sdk_roots.contains_key("node"));
    assert_eq!(serde_json::to_value(saved.lsp_commands).unwrap(), commands);
    for sdk in [&old, &new] {
        assert!(!sdk.join("bin/node.args").exists());
    }
}

#[cfg(unix)]
#[gpui::test]
fn lsp_browse_php_edit_cancel_apply_reopen_and_reset(cx: &mut TestAppContext) {
    use alula_code::navigation::{GoPaths, lsp};
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    let first = tmp.path().join("first server");
    let second = tmp.path().join("用户's PHP server");
    fake_tool(&first);
    fake_tool(&second);
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    expand_server(win, "lsp-entry-10", "lsp-command-10");
    let draft = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).go.inputs[10].read(cx).value().to_string())
    };
    pick_tool(&view, win, "sdk-browse-10", (true, false), Ok(Some(&first)));
    assert_eq!(
        lsp::program(&draft(win), &GoPaths::default()).unwrap(),
        (first.clone(), vec!["--stdio".into()])
    );
    win.update(|_, cx| assert!(view.read(cx).settings.lsp_commands.is_empty()));
    click(win, "sdk-input-10");
    win.simulate_keystrokes("cmd-a");
    let edited = r#""/missing old" --stdio --log "a b" '' '$HOME'"#;
    win.simulate_input(edited);
    pick_tool(&view, win, "sdk-browse-10", (true, false), Ok(None));
    assert_eq!(draft(win), edited);
    for path in [&first, &second] {
        pick_tool(&view, win, "sdk-browse-10", (true, false), Ok(Some(path)));
        let (program, args) = lsp::program(&draft(win), &GoPaths::default()).unwrap();
        assert_eq!(program, *path);
        assert_eq!(args, ["--stdio", "--log", "a b", "", "$HOME"]);
    }
    let command = draft(win);
    click(win, "sdk-apply-10");
    let saved = store.load().unwrap();
    assert_eq!(saved.lsp_commands["php"], command);
    assert_eq!(saved.lsp_commands.len(), 1);
    assert!(!saved.lsp_enabled);
    click(win, "settings-general");
    click(win, "settings-languages");
    assert_eq!(draft(win), command);
    assert!(win.simulate_close());
    let (next, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    expand_server(win, "lsp-entry-10", "lsp-command-10");
    win.update(|_, cx| {
        assert_eq!(
            next.read(cx).go.inputs[10].read(cx).value().to_string(),
            command
        )
    });
    click(win, "sdk-reset-10");
    assert!(store.load().unwrap().lsp_commands.is_empty());
    pick_tool(
        &next,
        win,
        "sdk-browse-10",
        (true, false),
        Ok(Some(&second)),
    );
    win.update(|_, cx| {
        assert_eq!(
            lsp::program(
                &next.read(cx).go.inputs[10].read(cx).value(),
                &GoPaths::default()
            )
            .unwrap()
            .1,
            ["--stdio"]
        )
    });
    assert!(!second.with_extension("args").exists());
}

#[cfg(unix)]
#[gpui::test]
fn lsp_browse_errors_keep_manual_command_and_sdk_directory(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let project = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let good = tools.path().join("gopls");
    let bad = tools.path().join("plain");
    let internal = project.path().join("inside");
    let link = tools.path().join("linked");
    fake_tool(&good);
    fake_tool(&internal);
    std::os::unix::fs::symlink(&internal, &link).unwrap();
    fs::write(&bad, "text").unwrap();
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    expand_server(cx, "lsp-entry-3", "lsp-command-3");
    click(cx, "sdk-input-3");
    cx.simulate_keystrokes("cmd-a");
    let manual = format!("'{}' --log 'manual value'", good.display());
    cx.simulate_input(&manual);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).settings.lsp_commands["go"], manual));
    for result in [
        Ok(Some(bad.as_path())),
        Ok(Some(tools.path())),
        Ok(Some(internal.as_path())),
        Ok(Some(link.as_path())),
        Err(anyhow::anyhow!("dialog error")),
    ] {
        pick_tool(&view, cx, "sdk-browse-3", (true, false), result);
        assert!(cx.debug_bounds("sdk-error-3").is_some());
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.settings.lsp_commands["go"], manual);
            assert_eq!(s.go.inputs[3].read(cx).value().to_string(), manual);
        });
    }
    click(cx, "sdk-input-3");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("old --bad '");
    pick_tool(&view, cx, "sdk-browse-3", (true, false), Ok(Some(&good)));
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).go.inputs[3].read(cx).value().to_string(),
            "old --bad '"
        )
    });
    click(cx, "sdk-reset-3");
    pick_tool(&view, cx, "sdk-browse-3", (true, false), Ok(Some(&good)));
    cx.update(|_, cx| {
        assert!(
            view.read(cx).go.error.is_none(),
            "{:?}",
            view.read(cx).go.error
        )
    });
    fs::remove_file(&good).unwrap();
    click(cx, "sdk-apply-3");
    cx.update(|_, cx| assert!(view.read(cx).settings.lsp_commands.is_empty()));
    expand_server(cx, "lsp-entry-3", "lsp-command-3");
    fs::create_dir_all(tools.path().join("src/runtime")).unwrap();
    pick_tool(
        &view,
        cx,
        "sdk-browse-0",
        (true, true),
        Ok(Some(tools.path())),
    );
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).settings.go_root,
            Some(tools.path().canonicalize().unwrap())
        )
    });
    click(cx, "sdk-reset-0");
    cx.update(|_, cx| assert!(view.read(cx).settings.go_root.is_none()));
    let go = tools.path().join("bin/go");
    fs::create_dir_all(go.parent().unwrap()).unwrap();
    fake_tool(&go);
    pick_tool(&view, cx, "sdk-browse-0", (true, true), Ok(Some(&go)));
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).settings.go_root,
            Some(tools.path().canonicalize().unwrap())
        )
    });
    assert!(!go.with_extension("args").exists());
}

#[cfg(unix)]
#[gpui::test]
fn lsp_browse_launches_selected_tool_only_on_navigation(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("my 'language' server");
    let record = bin.with_extension("args");
    fake_tool(&bin);
    click(cx, "file-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("makeReport")
    });
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    click(cx, "lsp-enabled");
    expand_server(cx, "lsp-entry-3", "lsp-command-3");
    click(cx, "sdk-input-3");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(r#"old-bin --config "folder with spaces" '$HOME' ''"#);
    pick_tool(&view, cx, "sdk-browse-3", (true, false), Ok(Some(&bin)));
    click(cx, "sdk-apply-3");
    poll_until(&view, cx, |s| s.go.detected.is_some());
    assert!(!record.exists());
    let advanced = cx.debug_bounds("languages-advanced").unwrap();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let point = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let offset = s.content.find("makeReport").unwrap() + 2;
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(offset..offset, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        point,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    assert_eq!(
        fs::read_to_string(record).unwrap(),
        "--config\nfolder with spaces\n$HOME\n\n"
    );
    assert!(cx.debug_bounds("lsp-fallback").is_some());
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    poll_until(&view, cx, |s| s.go.detected.is_some());
    assert!(cx.debug_bounds("lsp-last-report").is_none());
    assert_eq!(cx.debug_bounds("languages-advanced").unwrap(), advanced);
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("lsp-fallback").is_some());
}

#[cfg(unix)]
#[gpui::test]
fn lsp_browse_auto_fills_rechecks_and_protects_drafts(cx: &mut TestAppContext) {
    use alula_code::navigation::{GoPaths, lsp};
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    let tools = tmp.path().join("local tools");
    fs::create_dir_all(tools.join("bin")).unwrap();
    let php = tools.join("bin/intelephense");
    let go = tools.join("bin/gopls");
    for bin in [&php, &go] {
        fake_tool(bin);
    }
    let mut settings = alula_platform::Settings {
        go_path: Some(tools.clone()),
        ..Default::default()
    };
    let manual = format!("'{}' --custom", go.display());
    settings.lsp_commands.insert("go".into(), manual.clone());
    store.save(&settings).unwrap();
    let (view, cx) = configured_workspace(cx, store.clone());
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    let wait =
        |cx: &mut gpui::VisualTestContext| poll_until(&view, cx, |s| s.go.detected.is_some());
    let text = |cx: &mut gpui::VisualTestContext, i: usize| {
        cx.update(|_, cx| view.read(cx).go.inputs[i].read(cx).value().to_string())
    };
    wait(cx);
    assert_eq!(text(cx, 3), manual);
    let auto = text(cx, 10);
    assert_eq!(
        lsp::program(&auto, &GoPaths::default()).unwrap(),
        (php.canonicalize().unwrap(), vec!["--stdio".into()])
    );
    assert_eq!(store.load().unwrap().lsp_commands, settings.lsp_commands);
    expand_server(cx, "lsp-entry-10", "lsp-command-10");
    click(cx, "sdk-apply-10");
    wait(cx);
    assert_eq!(store.load().unwrap().lsp_commands, settings.lsp_commands);
    click(cx, "sdk-input-10");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("draft --custom");
    scroll_tools(cx, 9999.);
    // Change the actual search path while the PHP command is being edited.
    let new_tools = tmp.path().join("other tools");
    fs::create_dir_all(new_tools.join("src")).unwrap();
    fs::create_dir_all(new_tools.join("bin")).unwrap();
    let new_php = new_tools.join("bin/intelephense");
    let new_go = new_tools.join("bin/gopls");
    fake_tool(&new_php);
    fake_tool(&new_go);
    expand_server(cx, "lsp-entry-3", "lsp-command-3");
    pick_tool(
        &view,
        cx,
        "sdk-browse-1",
        (false, true),
        Ok(Some(&new_tools)),
    );
    click(cx, "settings-languages");
    click(cx, "recheck-tools");
    wait(cx);
    assert_eq!(text(cx, 3), manual);
    assert_eq!(text(cx, 10), "draft --custom");
    expand_server(cx, "lsp-entry-10", "lsp-command-10");
    pick_tool(&view, cx, "sdk-browse-10", (true, false), Ok(Some(&go)));
    let picked = text(cx, 10);
    assert_eq!(
        lsp::program(&picked, &GoPaths::default()).unwrap(),
        (go.clone(), vec!["--custom".into()])
    );
    click(cx, "settings-general");
    click(cx, "settings-languages");
    wait(cx);
    assert_eq!(text(cx, 10), picked);
    expand_server(cx, "lsp-entry-10", "lsp-command-10");
    click(cx, "sdk-apply-10");
    wait(cx);
    assert_eq!(store.load().unwrap().lsp_commands["php"], picked);
    click(cx, "sdk-reset-10");
    wait(cx);
    assert_eq!(
        lsp::program(&text(cx, 10), &GoPaths::default()).unwrap(),
        (new_php.canonicalize().unwrap(), vec!["--stdio".into()])
    );
    assert_eq!(store.load().unwrap().lsp_commands, settings.lsp_commands);
    scroll_tools(cx, 9999.);
    expand_server(cx, "lsp-entry-3", "lsp-command-3");
    click(cx, "sdk-reset-3");
    wait(cx);
    assert_eq!(
        lsp::program(&text(cx, 3), &GoPaths::default()).unwrap(),
        (new_go.canonicalize().unwrap(), vec![])
    );
    fs::create_dir_all(tools.join("src")).unwrap();
    expand_server(cx, "lsp-entry-3", "lsp-command-3");
    pick_tool(&view, cx, "sdk-browse-1", (false, true), Ok(Some(&tools)));
    click(cx, "settings-languages");
    wait(cx);
    assert_eq!(text(cx, 10), auto);
    assert_eq!(
        lsp::program(&text(cx, 3), &GoPaths::default()).unwrap(),
        (go.canonicalize().unwrap(), vec![])
    );
    assert!(store.load().unwrap().lsp_commands.is_empty());
}

#[cfg(unix)]
#[gpui::test]
fn lsp_missing_node_recheck_and_reopen(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    let server = tmp.path().join("intelephense");
    fs::write(&server, "#!/usr/bin/env node\n").unwrap();
    fs::set_permissions(&server, fs::Permissions::from_mode(0o755)).unwrap();
    let sdk = tmp.path().join("new runtime");
    fs::create_dir_all(sdk.join("bin")).unwrap();
    let mut settings = alula_platform::Settings::default();
    settings.sdk_roots.insert("node".into(), sdk.clone());
    settings
        .lsp_commands
        .insert("php".into(), format!("'{}' --stdio", server.display()));
    store.save(&settings).unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    poll_until(&view, win, |s| s.go.detected.is_some());
    for width in [1400., 820.] {
        win.simulate_resize(size(px(width), px(760.)));
        win.run_until_parked();
        expand_server(win, "lsp-entry-10", "lsp-command-10");
        reveal_tool(win, "lsp-detail-10");
        let pane = win.debug_bounds("settings-content").unwrap();
        let warning = win
            .debug_bounds("lsp-detail-10")
            .expect("missing Node warning");
        assert!(win.debug_bounds("lsp-unavailable-php").is_some());
        assert!(
            warning.top() >= pane.top() && warning.bottom() <= pane.bottom(),
            "{pane:?} {warning:?}"
        );
    }
    let node = sdk.join("bin/node");
    fake_tool(&node);
    scroll_tools(win, 9999.);
    reveal_tool(win, "recheck-tools");
    click(win, "recheck-tools");
    poll_until(&view, win, |s| s.go.detected.is_some());
    reveal_tool(win, "lsp-available-php");
    assert!(win.debug_bounds("lsp-available-php").is_some());
    assert!(!node.with_extension("args").exists());
    assert!(win.simulate_close());
    fs::remove_file(node).unwrap();
    let (view, win) = configured_workspace(cx, store);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    poll_until(&view, win, |s| s.go.detected.is_some());
    reveal_tool(win, "lsp-unavailable-php");
    assert!(win.debug_bounds("lsp-unavailable-php").is_some());
}

#[gpui::test]
fn lsp_budget_and_preload_persist_and_reconfigure(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    fs::write(store.path(), r#"{"lsp_enabled":true}"#).unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    let original = win.update(|_, cx| view.read(cx).server.clone().unwrap());
    reveal_tool(win, "languages-advanced");
    click(win, "languages-advanced");
    reveal_tool(win, "lsp-memory-minus");
    click(win, "lsp-memory-minus");
    click(win, "lsp-memory-plus");
    reveal_tool(win, "lsp-preload");
    click(win, "lsp-preload");
    reveal_tool(win, "lsp-memory-number");
    for (input, expected) in [
        ("1024", 1024),
        ("oops", 1024),
        ("1", 256),
        ("90000", 16384),
        ("1536", 1536),
    ] {
        click(win, "lsp-memory-number");
        win.simulate_keystrokes("cmd-a");
        win.simulate_input(input);
        win.simulate_keystrokes("enter");
        let saved =
            serde_json::from_slice::<serde_json::Value>(&fs::read(store.path()).unwrap()).unwrap();
        assert_eq!(saved["lsp_memory_mib"], expected);
        assert_eq!(saved["lsp_preload"], false);
    }
    win.update(|_, cx| {
        assert!(!Arc::ptr_eq(
            &original,
            view.read(cx).server.as_ref().unwrap()
        ))
    });
    assert!(win.simulate_close());
    let (_view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    reveal_tool(win, "languages-advanced");
    click(win, "languages-advanced");
    reveal_tool(win, "lsp-memory-plus");
    click(win, "lsp-memory-plus");
    reveal_tool(win, "lsp-preload");
    click(win, "lsp-preload");
    let saved =
        serde_json::from_slice::<serde_json::Value>(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["lsp_memory_mib"], 1792);
    assert_eq!(saved["lsp_preload"], true);
}

#[gpui::test]
fn file_limits_persist_independently_across_settings_sections(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    fs::write(
        store.path(),
        r#"{"lsp_enabled":true,"lsp_memory_mib":1024}"#,
    )
    .unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    let original = win.update(|_, cx| view.read(cx).server.clone().unwrap());
    reveal_tool(win, "languages-advanced");
    click(win, "languages-advanced");
    reveal_tool(win, "lsp-file-plus");
    click(win, "lsp-file-plus");
    assert!(!win.update(|_, cx| Arc::ptr_eq(&original, view.read(cx).server.as_ref().unwrap())));
    click(win, "settings-search");
    click(win, "scan-file-minus");
    let saved =
        || serde_json::from_slice::<serde_json::Value>(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved()["scan_file_mib"], 3);
    assert_eq!(saved()["lsp_file_mib"], 9);
    for (id, field, input, value) in [
        ("scan-file-number", "scan_file_mib", "99", 8),
        ("scan-file-number", "scan_file_mib", "0", 1),
        ("lsp-file-number", "lsp_file_mib", "99", 16),
    ] {
        if field == "lsp_file_mib" {
            click(win, "settings-languages");
            reveal_tool(win, id);
        }
        click(win, id);
        win.simulate_keystrokes("cmd-a");
        win.simulate_input(input);
        win.simulate_keystrokes("enter");
        assert_eq!(saved()[field], value);
    }
    assert!(win.simulate_close());
    let (_, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-search");
    click(win, "scan-file-plus");
    click(win, "settings-languages");
    reveal_tool(win, "languages-advanced");
    click(win, "languages-advanced");
    reveal_tool(win, "lsp-file-minus");
    click(win, "lsp-file-minus");
    assert_eq!(saved()["lsp_file_mib"], 15);
    assert_eq!(saved()["scan_file_mib"], 2);
    assert_eq!(saved()["lsp_memory_mib"], 1024);
}

#[gpui::test]
fn language_panel_titles_match_settings_headings_and_keep_full_width_disclosure(
    cx: &mut TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(temp.path().join("settings.json"));
    let (view, win) = configured_workspace(cx, store);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    for width in [820., 1440.] {
        win.simulate_resize(size(px(width), px(860.)));
        win.run_until_parked();
        for (id, panel, title, arrow, field) in [
            (
                "languages-advanced",
                "languages-advanced-panel",
                "languages-advanced-title",
                "languages-advanced-chevron",
                "lsp-memory-number",
            ),
            (
                "custom-languages",
                "custom-languages-panel",
                "custom-languages-title",
                "custom-languages-chevron",
                "reload-language-config",
            ),
        ] {
            reveal_tool(win, id);
            let header = win.debug_bounds(id).unwrap();
            let collapsed = win.debug_bounds(panel).unwrap().size.height;
            let text = win.debug_bounds(title).unwrap();
            let chevron = win.debug_bounds(arrow).unwrap();
            let language = win.debug_bounds("lsp-entry-3").unwrap();
            assert!(header.left() < language.left() && header.right() > language.right());
            assert_eq!(
                text.left(),
                header.left(),
                "group title should align with the start of the settings column"
            );
            assert!(text.right() < chevron.left() && chevron.left() - text.right() <= px(12.));
            assert!((chevron.center().y - text.center().y).abs() <= px(2.));
            assert!(header.size.height < language.size.height);
            click(win, title);
            win.run_until_parked();
            let expanded = win.debug_bounds(id).unwrap();
            let value = win
                .debug_bounds(field)
                .unwrap_or_else(|| panic!("missing {field}"));
            assert!(
                value.top() > expanded.bottom()
                    && value.bottom() <= win.debug_bounds("settings-content").unwrap().bottom()
            );
            let check_open = |win: &mut gpui::VisualTestContext, open: bool| {
                win.run_until_parked();
                assert_eq!(
                    win.debug_bounds(panel).unwrap().size.height > collapsed,
                    open,
                    "{id}"
                );
            };
            check_open(win, true);
            click(win, arrow);
            check_open(win, false);
            click(win, title);
            check_open(win, true);
            let area = win.debug_bounds(id).unwrap();
            win.simulate_click(
                point(area.center().x, area.center().y),
                Modifiers::default(),
            );
            check_open(win, false);
            win.update(|_, cx| assert!(view.read(cx).server.is_none()));
        }
    }
}

#[gpui::test]
fn settings_only_reserve_footer_space_for_actual_save_errors(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(temp.path().join("settings.json"));
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    let initial = win.debug_bounds("settings-content").unwrap();
    fs::write(store.path(), "{").unwrap();
    click(win, "lsp-preload");
    win.run_until_parked();
    assert!(win.debug_bounds("settings-content").unwrap().bottom() < initial.bottom());
    assert!(win.debug_bounds("settings-save-error").is_some());
    assert_eq!(fs::read_to_string(store.path()).unwrap(), "{");
    fs::write(store.path(), "{}").unwrap();
    click(win, "lsp-preload");
    win.run_until_parked();
    assert_eq!(win.debug_bounds("settings-content").unwrap(), initial);
    click(win, "settings-about");
    click(win, "copy-build");
    assert!(win.debug_bounds("feedback-toast").is_some());
    win.update(|_, cx| assert!(view.read(cx).settings_save_error.is_none()));
    assert_eq!(win.debug_bounds("settings-content").unwrap(), initial);
}

#[cfg(unix)]
#[gpui::test]
fn python_sdk_picker_pins_interpreter_and_preserves_directories(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let store = alula_platform::SettingsStore::new(root.join("settings.json"));
    let prefix = root.join("common prefix");
    let bin = prefix.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for (minor, patch) in [("3.11", "15"), ("3.12", "13")] {
        let base = root.join(format!("installs/Python.framework/Versions/{minor}"));
        fs::create_dir_all(base.join("bin")).unwrap();
        let header = base.join(format!("include/python{minor}/patchlevel.h"));
        fs::create_dir_all(header.parent().unwrap()).unwrap();
        fs::write(&header, format!("#define PY_VERSION \"{minor}.{patch}\"")).unwrap();
        let name = format!("python{minor}");
        let tool = base.join("bin").join(&name);
        fake_tool(&tool);
        symlink(tool, bin.join(&name)).unwrap();
    }
    let interpreter = bin.join("python3.12");
    let wrong = bin.join("python3.12-config");
    fake_tool(&wrong);
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    expand_server(win, "lsp-entry-5", "lsp-command-5");
    let choose = |cx: &mut gpui::VisualTestContext, path: Option<&Path>| {
        pick_tool(&view, cx, "sdk-browse-12", (true, true), Ok(path))
    };
    choose(win, Some(&interpreter));
    poll_until(&view, win, |s| s.go.detected.is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.go.error.is_none(), "{:?}", s.go.error);
        assert_eq!(s.go.installations[&12].version.as_deref(), Some("3.12.13"));
        assert!(s.go.installations[&12].path.ends_with("Versions/3.12"));
        assert!(s.server.is_none());
    });
    assert_eq!(store.load().unwrap().sdk_roots["python"], interpreter);
    choose(win, None);
    choose(win, Some(&wrong));
    assert!(win.debug_bounds("sdk-error-12").is_some());
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).go.inputs[12].read(cx).value().as_ref(),
            interpreter.to_str().unwrap()
        )
    });
    assert_eq!(store.load().unwrap().sdk_roots["python"], interpreter);
    assert!(win.simulate_close());

    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    poll_until(&view, win, |s| s.go.detected.is_some());
    expand_server(win, "lsp-entry-5", "lsp-command-5");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.go.inputs[12].read(cx).value().as_ref(),
            interpreter.to_str().unwrap()
        );
        assert_eq!(s.go.installations[&12].version.as_deref(), Some("3.12.13"));
    });
    click(win, "sdk-input-12");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(bin.join("python3.11").to_str().unwrap());
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| s.go.detected.is_some());
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).go.installations[&12].version.as_deref(),
            Some("3.11.15")
        )
    });
    let env = root.join("local venv");
    fs::create_dir_all(env.join("bin")).unwrap();
    fs::write(env.join("pyvenv.cfg"), "version = 3.12.13").unwrap();
    symlink(&interpreter, env.join("bin/python")).unwrap();
    for path in [env.join("bin/python"), env.clone()] {
        pick_tool(&view, win, "sdk-browse-12", (true, true), Ok(Some(&path)));
        poll_until(&view, win, |s| s.go.detected.is_some());
        win.update(|_, cx| assert_eq!(view.read(cx).go.installations[&12].path, env));
    }
    assert_eq!(store.load().unwrap().sdk_roots["python"], env);
    click(win, "sdk-reset-12");
    assert!(!store.load().unwrap().sdk_roots.contains_key("python"));
    assert!(!wrong.with_extension("12-config.args").exists());
    for minor in ["3.11", "3.12"] {
        assert!(
            !root
                .join(format!(
                    "installs/Python.framework/Versions/{minor}/bin/python{minor}.args"
                ))
                .exists()
        );
    }
}

#[gpui::test]
fn settings_search_finds_shortcut_actions_and_live_bindings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_resize(size(px(820.), px(620.)));
    win.simulate_keystrokes("cmd-,");
    let search = |win: &mut gpui::VisualTestContext, query: &str| {
        click(win, "settings-query");
        win.simulate_keystrokes("cmd-a");
        win.simulate_input(query);
        win.run_until_parked();
    };
    search(win, "实现");
    let bounds = win.debug_bounds("settings-content").unwrap();
    let implementation = win.debug_bounds("shortcut-implementation").unwrap();
    assert!(bounds.contains(&implementation.center()));
    assert!(win.debug_bounds("shortcut-declaration").is_none());
    assert!(win.debug_bounds("shortcut-query").is_none());
    click(win, "shortcut-implementation");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).recording_action.as_deref(),
            Some("implementation")
        )
    });
    win.simulate_keystrokes("ctrl-alt-9");
    click(win, "save-shortcut");
    assert_eq!(
        store.load().unwrap().shortcuts["implementation"],
        "ctrl-alt-9"
    );

    search(win, "快捷键  Ctrl+Alt+9");
    click(win, "secondary-implementation");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).recording_action.as_deref(),
            Some("implementation#2")
        )
    });
    // Escape is a recordable key. Dismiss the recording before searching again.
    click(win, "cancel-shortcut");
    search(win, "代码导航  鼠标左键 实现");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.recording_action.is_none());
        assert_eq!(
            s.settings_query.read(cx).value().as_str(),
            "代码导航  鼠标左键 实现"
        );
    });
    let reset = win.debug_bounds("reset-shortcut-implementation").unwrap();
    assert!(bounds.contains(&reset.center()) && reset.right() <= bounds.right());
    click(win, "reset-shortcut-implementation");
    assert!(
        !store
            .load()
            .unwrap()
            .shortcuts
            .contains_key("implementation")
    );
    search(win, "Ctrl+Alt+9");
    assert!(win.debug_bounds("settings-empty").is_some());

    search(win, "代码视图");
    let top = win.debug_bounds("settings-column").unwrap().top();
    scroll_tools(win, -300.);
    assert!(win.debug_bounds("settings-column").unwrap().top() < top);
    search(win, "跳转实现");
    assert_eq!(win.debug_bounds("settings-column").unwrap().top(), top);

    click(win, "settings-keys");
    click(win, "shortcut-query");
    win.simulate_input("全屏");
    win.run_until_parked();
    click(win, "changed-shortcuts");
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("  快捷键   ImpleMENTation ");
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).settings_query.read(cx).value().trim(),
            "快捷键   ImpleMENTation"
        )
    });
    click(win, "shortcut-implementation");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).recording_action.as_deref(),
            Some("implementation")
        )
    });
    click(win, "cancel-shortcut");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.settings_query.read(cx).value().is_empty());
        assert_eq!(s.shortcut_query.read(cx).value().as_str(), "全屏");
        assert!(s.shortcut_changed_only);
    });
    click(win, "changed-shortcuts");
    click(win, "shortcut-query");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("实现  代码导航");
    click(win, "shortcut-implementation");
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).recording_action.as_deref(),
            Some("implementation")
        )
    });
}

#[gpui::test]
fn right_tabs_pin_shortcut_and_layout_changes_keep_preferences(cx: &mut TestAppContext) {
    let action = "toggleRightTabsPin";
    assert_eq!(crate::shortcuts::defaults()[action], "");
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    fs::write(
        store.path(),
        r#"{"right_tabs_width":276.5,"right_tabs_auto_hide":true,"reduced_motion":true}"#,
    )
    .unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    let _repo = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-files");
    for layout in ["tab-placement-2", "tab-placement-1", "tab-placement-2"] {
        click(win, layout);
        assert!(win.debug_bounds("right-tabs-auto-hide").is_none());
        let saved = store.load().unwrap();
        assert!(saved.right_tabs_auto_hide);
        assert_eq!(saved.right_tabs_width, 276.5);
        assert_eq!(saved.right_tabs, layout == "tab-placement-2");
    }
    click(win, "settings-keys");
    click(win, "shortcut-query");
    win.simulate_input("固定  自动隐藏右侧标签栏");
    win.run_until_parked();
    click(win, "shortcut-toggleRightTabsPin");
    win.simulate_keystrokes("ctrl-alt-9");
    click(win, "save-shortcut");
    assert_eq!(store.load().unwrap().shortcuts[action], "ctrl-alt-9");
    win.simulate_keystrokes("escape");
    let reader_width = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| view.read(cx).reading.bounds[0].get().size.width)
    };
    let wide = reader_width(win);
    win.simulate_keystrokes("ctrl-alt-9");
    assert!(reader_width(win) < wide - px(200.));
    assert!(!store.load().unwrap().right_tabs_auto_hide);
    win.simulate_keystrokes("ctrl-alt-9");
    assert_eq!(reader_width(win), wide);
    assert!(store.load().unwrap().right_tabs_auto_hide);
    win.simulate_keystrokes("cmd-,");
    click(win, "reset-shortcut-toggleRightTabsPin");
    win.simulate_keystrokes("escape ctrl-alt-9");
    assert_eq!(reader_width(win), wide);
    let saved = store.load().unwrap();
    assert!(!saved.shortcuts.contains_key(action));
    assert!(saved.right_tabs && saved.right_tabs_auto_hide);
    assert_eq!(saved.right_tabs_width, 276.5);
}

#[gpui::test]
fn settings_search_includes_visible_choice_labels(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_keystrokes("cmd-, cmd-f");
    win.simulate_input("文件  顶部多行");
    win.run_until_parked();
    click(win, "tab-placement-1");
    win.update(|_, cx| assert!(view.read(cx).settings.wrap_tabs));
    win.simulate_keystrokes("escape escape");
    win.update(|_, cx| assert!(view.read(cx).page != Page::Settings));
}

#[gpui::test]
fn changelog_sidebar_and_navigation_preserve_the_local_draft(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_input("draft ");
    poll_until(&view, win, |s| s.tools.modified);
    let before = win.update(|_, cx| view.read(cx).reader.read(cx).value());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-about");
    click(win, "about-changelog");
    poll_until(&view, win, |s| s.changelog.selected().is_some());
    let width = |win: &mut gpui::VisualTestContext, ms| {
        win.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        win.update(|w, _| w.refresh());
        win.run_until_parked();
        win.debug_bounds("changelog-detail").unwrap().left()
    };
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = false));
    let full = width(win, 0);
    click(win, "sidebar-toggle");
    let closing = width(win, 70);
    assert!(px(0.) < closing && closing < full);
    assert_eq!(width(win, 240), px(0.));
    win.simulate_keystrokes("cmd-1");
    let opening = width(win, 70);
    assert!(px(0.) < opening && opening < full);
    assert_eq!(width(win, 240), full);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    click(win, "sidebar-toggle");
    assert_eq!(width(win, 0), px(0.));
    click(win, "project-label-0");
    click(win, "changelog-tab");
    click(win, "changelog-refresh");
    click(win, "changelog-close");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code && s.tools.editing && s.tools.modified);
        assert_eq!(s.reader.read(cx).value(), before);
        assert_eq!(s.reader.read(cx).cursor(), "draft ".len());
    });
}
