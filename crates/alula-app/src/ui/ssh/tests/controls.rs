use super::*;
use crate::shortcuts;
use gpui::EntityInputHandler;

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
