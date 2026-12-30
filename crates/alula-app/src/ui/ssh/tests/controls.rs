use super::*;
use crate::shortcuts;
use crate::ui::{Page, ShowSettings};
use gpui::{EntityInputHandler, Focusable};

#[gpui::test]
fn ssh_settings_gear_menu_and_shortcut_restore_host_search(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.run_until_parked();
    let gear = win.debug_bounds("settings").unwrap();
    let ssh = new_tab(&view, win);
    wait(&ssh, win);
    assert_eq!(win.debug_bounds("settings").unwrap(), gear);
    click(win, "ssh-filter");
    win.simulate_input("sample");
    win.run_until_parked();
    let check_return = |win: &mut VisualTestContext| {
        win.update(|w, cx| {
            let s = view.read(cx);
            assert_eq!(s.current_ssh(), Some(&ssh));
            let b = ssh.read(cx);
            assert!(b.busy.is_none());
            assert_eq!(b.filter.read(cx).value().as_ref(), "sample");
            assert!(b.filter.read(cx).focus_handle(cx).is_focused(w));
        });
    };
    click(win, "settings");
    click(win, "settings-appearance");
    click(win, "theme-2");
    win.update(|_, cx| assert!(view.read(cx).settings.theme == alula_platform::Theme::Dark));
    click(win, "settings");
    check_return(win);

    let bind = |win: &mut VisualTestContext, key: Option<&str>| {
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                shortcuts::set_binding(
                    &mut s.settings.shortcuts,
                    "settings",
                    key.map(str::to_owned),
                    true,
                )
                .unwrap();
                s.shortcut_runtime = shortcuts::Runtime::new(&s.settings.shortcuts);
                cx.notify();
            });
        });
        win.run_until_parked();
    };
    let key = &shortcuts::defaults()["settings"];
    bind(win, None);
    win.simulate_keystrokes(key);
    check_return(win);
    win.dispatch_action(ShowSettings);
    win.update(|_, cx| assert!(view.read(cx).page == Page::Settings));
    click(win, "back-workspace");
    check_return(win);

    bind(win, Some("f8"));
    win.simulate_keystrokes(key);
    check_return(win);
    win.simulate_keystrokes("f8");
    click(win, "settings-query");
    win.simulate_input("test");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Settings));
    win.simulate_keystrokes("escape");
    check_return(win);
    click(win, "ssh-add");
    win.simulate_keystrokes("f8");
    win.dispatch_action(ShowSettings);
    win.update(|_, cx| {
        assert!(view.read(cx).ssh_modal_active(cx));
        assert!(view.read(cx).page != Page::Settings);
    });
    click(win, "ssh-cancel");
}

#[gpui::test]
fn ssh_settings_follow_explicit_tab_changes(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let first = new_tab(&view, win);
    wait(&first, win);
    let second = new_tab(&view, win);
    wait(&second, win);
    click(win, "settings");
    click(win, "ssh-project-tab-0");
    wait(&first, win);
    win.update(|_, cx| assert_eq!(view.read(cx).current_ssh(), Some(&first)));
    click(win, "settings");
    click(win, "ssh-local");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh.is_none() && s.page == Page::Code);
    });
    // A local settings page can itself have been left open under the SSH tab.
    click(win, "settings");
    click(win, "ssh-project-tab-1");
    wait(&second, win);
    click(win, "settings");
    click(win, "back-workspace");
    win.update(|_, cx| assert_eq!(view.read(cx).current_ssh(), Some(&second)));
    click(win, "ssh-local");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Settings));
    click(win, "back-workspace");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Code));
}

#[gpui::test]
fn ssh_settings_resolve_local_file_and_project_actions(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first.txt");
    let second = root.path().join("second.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&second, "second").unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[first], w, cx)));
    poll_until(&view, win, |s| s.content_loaded && s.content == "first");

    let ssh = new_tab(&view, win);
    wait(&ssh, win);
    click(win, "settings");
    win.dispatch_action(crate::ui::OpenPath);
    win.simulate_input("missing");
    win.simulate_keystrokes("enter escape");
    win.update(|_, cx| assert!(view.read(cx).ssh_settings.is_some()));
    win.dispatch_action(crate::ui::OpenPath);
    win.simulate_input(second.to_str().unwrap());
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| s.content_loaded && s.content == "second");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh.is_none() && s.ssh_settings.is_none() && s.page == Page::Code);
    });

    click(win, "ssh-project-tab-0");
    wait(&ssh, win);
    click(win, "settings");
    click(win, "close-project-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.projects.is_empty());
        assert_eq!(s.current_ssh(), Some(&ssh));
    });
    click(win, "settings");
    click(win, "back-workspace");
    win.update(|_, cx| assert_eq!(view.read(cx).current_ssh(), Some(&ssh)));
}

#[gpui::test]
fn ssh_compact_actions_and_host_form_scale_with_interface_font(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let ssh = new_tab(&view, win);
    wait(&ssh, win);
    for (font, theme) in [
        (13, alula_platform::Theme::Light),
        (16, alula_platform::Theme::Light),
        (19, alula_platform::Theme::Dark),
    ] {
        win.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.settings.ui_size = font;
                s.settings.theme = theme;
                s.apply_theme(w, cx);
            });
        });
        win.run_until_parked();
        let [title, detail, source, add] = [
            "ssh-empty-title",
            "ssh-empty-detail",
            "ssh-empty-source",
            "ssh-add",
        ]
        .map(|id| win.debug_bounds(id).unwrap());
        assert!(title.bottom() <= detail.top() && detail.bottom() <= source.top());
        assert!(source.bottom() < add.top());
        for line in [detail, source] {
            assert!(line.size.height <= px(f32::from(font) * 1.6), "{line:?}");
            assert!((line.center().x - add.center().x).abs() <= px(1.));
        }
        assert!(add.size.height >= px(24.));
        if font == 16 {
            assert_eq!(add.size.height, px(24.));
        }
        click(win, "ssh-add");
        win.simulate_input("sample");
        win.simulate_keystrokes("tab");
        win.simulate_input("example.invalid");
        win.run_until_parked();
        let [card, title, first, last, hint, cancel, save] = [
            "ssh-modal",
            "ssh-modal-title",
            "ssh-host-input-0",
            "ssh-host-input-4",
            "ssh-host-hint",
            "ssh-cancel",
            "ssh-submit",
        ]
        .map(|id| win.debug_bounds(id).unwrap());
        assert!(card.top() > px(0.) && card.bottom() < px(640.));
        assert!(title.bottom() < first.top() && first.left() == last.left());
        assert!(last.bottom() < hint.top() && hint.bottom() < save.top());
        assert!(cancel.right() < save.left() && save.right() < card.right());
        assert_eq!(cancel.top(), save.top());
        assert_eq!(cancel.size.height, save.size.height);
        assert_eq!(save.size.height, add.size.height);
        win.update(|_, cx| {
            let Some(Modal::Host(inputs)) = &ssh.read(cx).modal else {
                panic!("host form closed while typing")
            };
            assert_eq!(inputs[0].read(cx).value(), "sample");
            assert_eq!(inputs[1].read(cx).value(), "example.invalid");
        });
        click(win, "ssh-cancel");
        win.update(|_, cx| assert!(ssh.read(cx).modal.is_none()));
    }
}

#[gpui::test]
fn ssh_file_actions_only_use_configured_shortcuts(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let file = root.join("draft.txt");
    fs::write(&file, "before").unwrap();
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    click(win, "ssh-toggle-edit");
    win.simulate_input("edit");
    fs::write(root.join("extra.txt"), "").unwrap();

    let keys = shortcuts::defaults();
    let save = &keys["saveFile"];
    let close = &keys["closeFile"];
    let check_untouched = |win: &mut VisualTestContext| {
        wait(&ssh, win);
        assert_eq!(fs::read_to_string(&file).unwrap(), "before");
        win.update(|_, cx| {
            let s = ssh.read(cx);
            assert!(s.modal.is_none() && s.documents[0].dirty);
            assert_eq!(s.state.entries.len(), 1);
        });
    };
    win.simulate_keystrokes(&format!("shift-{save} shift-{close} shift-f5"));
    check_untouched(win);
    let bindings = |win: &mut VisualTestContext, bindings: &[(&str, Option<&str>)]| {
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                for &(id, key) in bindings {
                    shortcuts::set_binding(
                        &mut s.settings.shortcuts,
                        id,
                        key.map(str::to_owned),
                        true,
                    )
                    .unwrap();
                }
                s.shortcut_runtime = shortcuts::Runtime::new(&s.settings.shortcuts);
                cx.notify();
            });
        });
    };
    bindings(
        win,
        &[("saveFile", None), ("closeFile", None), ("refresh", None)],
    );
    win.simulate_keystrokes(&format!("{save} {close} f5"));
    check_untouched(win);
    bindings(
        win,
        &[
            ("saveFile", Some("s")),
            ("closeFile", Some("w")),
            ("toggleEdit", Some("e")),
        ],
    );
    for field in ["ssh-path", "ssh-filter"] {
        click(win, field);
        win.simulate_input("swe");
        check_untouched(win);
    }
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.location.read(cx).value().contains("swe"));
        assert_eq!(s.filter.read(cx).value().as_ref(), "swe");
    });
    win.simulate_keystrokes("escape");
    click(win, "ssh-editor");
    bindings(
        win,
        &[
            ("saveFile", None),
            ("saveFile#2", Some("f8")),
            ("closeFile", Some("f9")),
            ("refresh", Some("f10")),
        ],
    );
    win.simulate_keystrokes(&format!("{save} {close} f5 shift-f8 shift-f9 shift-f10"));
    check_untouched(win);
    win.simulate_keystrokes("f10");
    wait(&ssh, win);
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.entries.len(), 2));
    win.simulate_keystrokes("f8");
    wait(&ssh, win);
    assert_eq!(fs::read_to_string(file).unwrap(), "editbefore");
    win.simulate_keystrokes("f9");
    win.update(|_, cx| assert!(ssh.read(cx).documents.is_empty()));
}

#[gpui::test]
fn ssh_file_filter_keeps_selection_and_upload_directory_until_enter(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for dir in ["a", "b"] {
        fs::create_dir(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("main.rs"), dir).unwrap();
    }
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    for row in ["ssh-open-0", "ssh-open-2", "ssh-open-3"] {
        click(win, row);
        wait(&ssh, win);
    }
    let selected = |win: &mut VisualTestContext, dir: &str| {
        win.update(|_, cx| {
            let s = ssh.read(cx);
            let path = root.join(dir).join("main.rs");
            assert_eq!(s.documents[s.active].path, path.to_string_lossy());
            assert_eq!(s.state.selected.as_deref(), path.to_str());
            assert_eq!(Path::new(s.state.target_dir()), root.join(dir));
        })
    };
    click(win, "ssh-filter");
    win.simulate_input(".rs");
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.filter_cursor, Some(3)));
    assert!(win.debug_bounds("ssh-picked-3").is_some());
    win.simulate_keystrokes("enter");
    wait(&ssh, win);
    selected(win, "b");
    click(win, "ssh-filter");
    win.simulate_keystrokes("up up down up");
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.filter_cursor, Some(1)));
    assert!(win.debug_bounds("ssh-picked-1").is_some());
    selected(win, "b");
    fs::write(root.join("a/extra.rs"), "").unwrap();
    click(win, "ssh-refresh");
    wait(&ssh, win);
    win.update(|_, cx| {
        let state = &ssh.read(cx).state;
        assert_eq!(state.filter_cursor, Some(2));
        assert_eq!(
            state.picked_key().as_deref(),
            root.join("a/main.rs").to_str()
        );
    });
    selected(win, "b");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert!(ssh.read(cx).filter.read(cx).value().is_empty()));
    selected(win, "b");
    win.simulate_input("missing");
    win.simulate_keystrokes("down enter");
    selected(win, "b");
    win.simulate_keystrokes("escape");
    win.simulate_input("main");
    win.simulate_keystrokes("up enter");
    wait(&ssh, win);
    selected(win, "a");
}

#[gpui::test]
fn ssh_host_search_respects_ime_and_scrolls_to_the_picked_host(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let ssh = new_tab(&view, win);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config");
    let mut config = String::from("Host other\n");
    for i in 0..24 {
        config.push_str(&format!("Host lab{i:02}\n User developer\n"));
    }
    fs::write(&path, config).unwrap();
    let Some(server) = local_server() else { return };
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.config = Some(path);
            s.test_server = Some((server, temp.path().to_string_lossy().into_owned()));
            s.load_hosts(cx);
        });
    });
    wait(&ssh, win);
    click(win, "ssh-filter");
    win.update(|w, cx| {
        ssh.read(cx).filter.clone().update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "dev", None, w, cx);
        });
    });
    win.simulate_keystrokes("enter");
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.state.alias.is_empty() && s.filter.read(cx).has_marked_text());
    });
    win.simulate_input("developer");
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert_eq!(s.filter.read(cx).value().as_ref(), "developer");
        assert_eq!(s.state.visible.len(), 24);
    });
    win.simulate_keystrokes("down escape");
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.visible.len(), 25));
    win.simulate_input("lab");
    for _ in 0..20 {
        win.simulate_keystrokes("down");
    }
    win.simulate_keystrokes("up");
    win.update(|_, cx| {
        let state = &ssh.read(cx).state;
        assert_eq!(state.filter_cursor, Some(19));
        assert!(state.scroll.0.borrow().base_handle.offset().y < px(0.));
    });
    assert!(win.debug_bounds("ssh-host-picked-20").is_some());
    click(win, "ssh-refresh");
    wait(&ssh, win);
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.filter_cursor, Some(19)));
    win.simulate_keystrokes("enter");
    wait(&ssh, win);
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.alias, "lab19"));
}

#[test]
fn ssh_tree_tooltip_uses_local_units_and_time_only_with_details() {
    let mut row = super::super::tree::Row {
        path: "/src/entry".into(),
        depth: 1,
        expanded: false,
        kind: super::super::Kind::File,
        size: Some(1536),
        modified: Some(1_700_000_000),
    };
    assert_eq!(row.tooltip(false), "/src/entry");
    let time: chrono::DateTime<chrono::Local> =
        (std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000)).into();
    let date = time.format("%Y-%m-%d %H:%M");
    assert_eq!(
        row.tooltip(true),
        format!("/src/entry  ·  1.5 KiB  ·  {date}")
    );
    row.size = None;
    assert_eq!(row.tooltip(true), format!("/src/entry  ·  {date}"));
    row.modified = None;
    assert_eq!(row.tooltip(true), "/src/entry");
}
