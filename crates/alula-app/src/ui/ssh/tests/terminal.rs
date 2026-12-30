use super::*;
use crate::{
    shortcuts,
    ui::{Page, ToggleTerminal, virtual_tests::answer_dialog},
};
use gpui::Focusable;
use std::os::unix::fs::PermissionsExt;

// Exercise the real PTY and input handler without interpreting any test input
// as commands. Keep each tab's recording outside the fixture's SFTP tree.
fn connect(
    view: &Entity<Workspace>,
    win: &mut VisualTestContext,
    server: &Path,
    root: &Path,
) -> (Entity<Browser>, tempfile::TempDir) {
    let (ssh, config) = connect_fixture(view, win, server, root, FIXTURE_HOST);
    let script = config.path().join("record");
    fs::write(&script, "#!/bin/sh\nexec /bin/cat > \"$0.input\"\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    win.update(|_, cx| {
        ssh.update(cx, |b, _| {
            b.connection.as_mut().unwrap().test_terminal = Some(script)
        })
    });
    (ssh, config)
}

#[gpui::test]
fn ssh_terminal_shortcuts_and_input_are_scoped_to_the_focused_view(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().canonicalize().unwrap();
    let file = dir.join("draft.txt");
    fs::write(&file, "").unwrap();
    let (view, win) = workspace(cx);
    let (ssh, config) = connect(&view, win, &server, &dir);
    let keys = shortcuts::defaults();
    click(win, "ssh-upload");
    win.simulate_keystrokes(&keys["terminal"]);
    win.dispatch_action(ToggleTerminal);
    win.update(|_, cx| {
        let b = ssh.read(cx);
        assert!(b.modal.is_some() && !b.terminal.is_some());
    });
    click(win, "ssh-cancel");
    click(win, "ssh-open-0");
    wait(&ssh, win);
    click(win, "ssh-toggle-edit");
    win.simulate_input("draft");
    win.run_until_parked();
    click(win, "settings");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Settings));
    click(win, "settings-editor");
    click(win, "numbers");
    click(win, "back-workspace");
    win.update(|w, cx| {
        assert_eq!(view.read(cx).current_ssh(), Some(&ssh));
        assert!(view.read(cx).settings.hide_line_numbers && !ssh.read(cx).line_numbers);
        let doc = &ssh.read(cx).documents[0];
        assert!(doc.dirty && doc.editing && doc.editor.read(cx).focus_handle(cx).is_focused(w));
        assert_eq!(doc.editor.read(cx).value().as_ref(), "draft");
    });
    let bind = |win: &mut VisualTestContext, key: Option<&str>| {
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                shortcuts::set_binding(
                    &mut s.settings.shortcuts,
                    "terminal",
                    key.map(str::to_owned),
                    true,
                )
                .unwrap();
                s.shortcut_runtime = shortcuts::Runtime::new(&s.settings.shortcuts);
                cx.notify();
            })
        });
    };
    bind(win, None);
    win.simulate_keystrokes(&keys["terminal"]);
    win.update(|_, cx| assert!(!ssh.read(cx).terminal.is_some()));
    // The footer remains usable with an editor focused and the shortcut unbound.
    click(win, "terminal");
    win.update(|w, cx| assert!(ssh.read(cx).terminal.focused(w, cx)));
    click(win, "terminal");
    win.update(|_, cx| assert!(!ssh.read(cx).terminal.visible));
    bind(win, Some("f8"));
    win.simulate_keystrokes("f8");
    let id = win.update(|w, cx| {
        let t = ssh.read(cx).terminal.as_ref().unwrap();
        assert!(t.read(cx).focus_handle(cx).is_focused(w));
        t.entity_id()
    });
    win.simulate_keystrokes(&keys["settings"]);
    win.update(|w, cx| {
        assert!(view.read(cx).page == Page::Settings);
        assert!(!ssh.read(cx).terminal.focused(w, cx));
    });
    win.simulate_keystrokes("escape");
    win.update(|w, cx| {
        let b = ssh.read(cx);
        assert_eq!(view.read(cx).current_ssh(), Some(&ssh));
        assert!(b.online() && b.terminal.visible && b.terminal.focused(w, cx));
        assert_eq!(b.terminal.as_ref().unwrap().entity_id(), id);
        assert!(!view.read(cx).terminal.is_some());
    });
    click(win, "ssh-local");
    click(win, "ssh-project-tab-0");
    win.update(|w, cx| assert!(ssh.read(cx).terminal.focused(w, cx)));
    win.simulate_input("remote");
    win.simulate_keystrokes("enter");
    let input = config.path().join("record.input");
    poll_until(&view, win, |_| {
        fs::read(&input).is_ok_and(|s| s == b"remote\n")
    });
    for action in ["saveFile", "toggleEdit", "closeFile"] {
        win.simulate_keystrokes(&keys[action]);
    }
    wait(&ssh, win);
    assert_eq!(fs::read(&file).unwrap(), b"");
    win.update(|_, cx| {
        let b = ssh.read(cx);
        assert!(b.modal.is_none() && b.documents[0].dirty && b.documents[0].editing);
        assert_eq!(b.documents[0].editor.read(cx).value().as_ref(), "draft");
    });
    click(win, "settings");
    win.simulate_keystrokes("f8");
    win.update(|_, cx| {
        assert_eq!(view.read(cx).current_ssh(), Some(&ssh));
        assert!(!ssh.read(cx).terminal.visible);
    });
    click(win, "settings");
    win.dispatch_action(ToggleTerminal);
    // A launch failure must not replace the existing session or open a local shell.
    fs::remove_file(config.path().join("record")).unwrap();
    click(win, "new-terminal");
    win.update(|_, cx| {
        let b = ssh.read(cx);
        assert!(b.online() && !b.error.is_empty());
        assert!(b.terminal.visible && b.terminal.as_ref().unwrap().entity_id() == id);
        assert!(!view.read(cx).terminal.is_some());
    });
}

#[gpui::test]
fn ssh_terminals_are_owned_by_individual_connections(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().canonicalize().unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| view.update(cx, |s, cx| s.open(dir.clone(), cx)));
    poll_until(&view, win, |s| s.project_ready() && !s.busy);
    let local_button = win.debug_bounds("terminal").unwrap();
    let toolbar = win.debug_bounds("workspace-toolbar").unwrap();
    assert!(toolbar.contains(&local_button.center()));
    let top_right = win.debug_bounds("settings").unwrap().center();
    click(win, "terminal");
    let local = win.update(|_, cx| view.read(cx).terminal.as_ref().unwrap().entity_id());
    let (a, _config_a) = connect(&view, win, &server, &dir);
    let active = |win: &mut VisualTestContext| {
        win.update(|_, cx| {
            let s = view.read(cx).current_ssh().unwrap().read(cx);
            assert!(s.online() && s.terminal.visible);
            s.terminal.as_ref().unwrap().entity_id()
        })
    };
    // The same gear opens settings without activating either shell.
    assert_eq!(win.debug_bounds("settings").unwrap().center(), top_right);
    click(win, "settings");
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Settings && s.current_ssh().is_none());
        assert_eq!(s.active_ssh, Some(0));
        assert!(s.terminal.visible && !s.terminal.focused(w, cx));
        assert_eq!(s.terminal.as_ref().unwrap().entity_id(), local);
        assert!(a.read(cx).online() && !a.read(cx).terminal.is_some());
    });
    click(win, "back-workspace");
    win.update(|_, cx| assert_eq!(view.read(cx).current_ssh(), Some(&a)));
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    let remote_button = win.debug_bounds("terminal").unwrap();
    click(win, "terminal");
    let first = active(win);
    assert_ne!(first, local);
    click(win, "new-terminal");
    let second = active(win);
    assert_ne!(second, first);
    click(win, "select-terminal-0");
    assert_eq!(active(win), first);
    click(win, "close-terminal-0");
    assert_eq!(active(win), second);
    let (b, _config_b) = connect(&view, win, &server, &dir);
    win.update(|_, cx| assert!(!b.read(cx).terminal.is_some()));
    win.simulate_keystrokes(&shortcuts::defaults()["terminal"]);
    let other = active(win);
    assert_ne!(other, second);
    click(win, "project-label-0");
    assert_eq!(win.debug_bounds("terminal").unwrap(), local_button);
    win.update(|_, cx| assert_eq!(view.read(cx).terminal.as_ref().unwrap().entity_id(), local));
    click(win, "ssh-project-tab-0");
    assert_eq!(active(win), second);
    win.update(|w, cx| assert!(a.read(cx).terminal.focused(w, cx)));
    click(win, "ssh-end");
    answer_dialog(win, "取消");
    assert_eq!(active(win), second);
    click(win, "ssh-end");
    answer_dialog(win, "断开连接");
    wait(&a, win);
    // GPUI retains stale debug bounds after a button disappears.
    win.simulate_click(remote_button.center(), Modifiers::default());
    win.dispatch_action(ToggleTerminal);
    win.simulate_keystrokes(&shortcuts::defaults()["terminal"]);
    win.update(|_, cx| {
        assert!(!a.read(cx).online() && !a.read(cx).terminal.is_some());
        let t = &view.read(cx).terminal;
        assert!(t.visible && t.as_ref().unwrap().entity_id() == local);
    });
    click(win, "ssh-project-tab-1");
    assert_eq!(active(win), other);
    click(win, "close-ssh-project-1");
    answer_dialog(win, "取消");
    assert_eq!(active(win), other);
    click(win, "close-ssh-project-1");
    answer_dialog(win, "关闭 SSH 标签");
    win.update(|_, cx| {
        assert!(!b.read(cx).online() && !b.read(cx).terminal.is_some());
        assert_eq!(view.read(cx).active_ssh, Some(0));
    });
}

#[gpui::test]
fn ssh_terminal_motion_docking_and_connection_loss(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let root = tempfile::tempdir().unwrap();
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let (ssh, _config) = connect(&view, win, &server, &root.path().canonicalize().unwrap());
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = false;
            s.settings.theme = alula_platform::Theme::Light;
            s.apply_theme(w, cx);
        })
    });
    let bottom = |win: &mut VisualTestContext| win.debug_bounds("ssh-body").unwrap().bottom();
    let closed = bottom(win);
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    let toggle = win.debug_bounds("terminal").unwrap();
    click(win, "terminal");
    sidebar::advance(win, 95);
    let opening = bottom(win);
    sidebar::advance(win, 200);
    let open = bottom(win);
    assert!(open < opening && opening < closed);
    assert_eq!(win.debug_bounds("terminal").unwrap(), toggle);
    click(win, "terminal");
    sidebar::advance(win, 95);
    let closing = bottom(win);
    assert!(open < closing && closing < closed);
    sidebar::advance(win, 200);
    assert_eq!(bottom(win), closed);
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.settings.theme = alula_platform::Theme::Dark;
            s.apply_theme(w, cx);
        })
    });
    click(win, "terminal");
    assert_eq!(bottom(win), open);
    click(win, "terminal-hide");
    assert_eq!(bottom(win), closed);
    click(win, "terminal");
    click(win, "terminal-dock");
    let terminal = win.debug_bounds("terminal-view").unwrap();
    assert!(win.debug_bounds("ssh-body").unwrap().right() <= terminal.left());
    assert!(terminal.bottom() <= win.debug_bounds("ssh-footer").unwrap().top());
    // With the narrow dock full, both the selected tab and the add button
    // must remain reachable as sessions are added or removed.
    for _ in 0..3 {
        click(win, "new-terminal");
    }
    win.run_until_parked();
    let visible = |win: &mut VisualTestContext, id| {
        let tab = win.debug_bounds(id).unwrap();
        let add = win.debug_bounds("new-terminal").unwrap();
        assert!(
            terminal.left() <= tab.left() && tab.right() <= add.left(),
            "{terminal:?} {tab:?} {add:?}"
        );
        assert!(add.right() <= terminal.right());
    };
    visible(win, "select-terminal-3");
    click(win, "close-terminal-3");
    win.run_until_parked();
    visible(win, "select-terminal-2");
    click(win, "ssh-filter");
    click(win, "terminal-fit");
    assert_eq!(win.debug_bounds("terminal").unwrap(), toggle);
    win.update(|w, cx| assert!(ssh.read(cx).terminal.focused(w, cx)));
    click(win, "ssh-upload");
    click(win, "ssh-cancel");
    win.update(|w, cx| assert!(ssh.read(cx).terminal.focused(w, cx)));
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            assert!(b.terminal.maximized);
            b.accept(Reply::Closed("disconnected".into()), w, cx);
            assert!(!b.terminal.is_some() && !b.terminal.visible && !b.terminal.maximized);
        });
    });
    win.run_until_parked();
    assert_eq!(bottom(win), closed);
}
