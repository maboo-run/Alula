use super::*;
use gpui::Focusable;

fn open_pair(view: &Entity<Workspace>, win: &mut VisualTestContext) -> Entity<Browser> {
    let ssh = new_tab(view, win);
    wait(&ssh, win);
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            b.state.alias = "demo".into();
            b.open_buffer("/one/src/main.go".into(), b"first".to_vec(), false, w, cx);
            b.open_buffer("/two/src/main.go".into(), b"second".to_vec(), false, w, cx);
            b.activate(0, w, cx);
        });
    });
    win.run_until_parked();
    ssh
}

#[gpui::test]
fn ssh_late_reload_updates_only_its_unchanged_document(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let ssh = open_pair(&view, win);
    for modified in [false, true] {
        click(win, "ssh-tab-0");
        if modified {
            click(win, "ssh-toggle-edit");
        }
        win.update(|_, cx| {
            ssh.update(cx, |b, cx| {
                b.reload_revision = Some(b.documents[0].revision);
                b.activate_on_open = true;
                b.begin("Reloading".into(), cx);
            });
        });
        if modified {
            win.simulate_input("draft");
            win.run_until_parked();
        }
        click(win, "ssh-tab-1");
        win.update(|w, cx| {
            ssh.update(cx, |b, cx| {
                assert_eq!(b.active, 1);
                let focused = b.documents[1].editor.read(cx).focus_handle(cx);
                assert!(focused.is_focused(w));
                let bytes = if modified { "remote" } else { "new" };
                let path = b.documents[0].path.clone();
                b.accept(Reply::Opened(path, bytes.into(), false), w, cx);
                assert_eq!(b.active, 1);
                assert_eq!(b.state.selected.as_ref(), Some(&b.documents[1].path));
                assert!(focused.is_focused(w));
                let first = &b.documents[0];
                assert_eq!(first.dirty, modified);
                assert_eq!(first.editing, modified);
                assert_eq!(b.error.is_empty(), !modified);
                assert_eq!(
                    first.editor.read(cx).value().as_ref(),
                    if modified { "draftnew" } else { "new" }
                );
            });
        });
    }
}

#[gpui::test]
fn ssh_late_open_in_another_session_keeps_both_selections(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let first = open_pair(&view, win);
    win.update(|w, cx| {
        first.update(cx, |b, cx| {
            b.focus.focus(w);
            b.activate_on_open = true;
            b.begin("Opening".into(), cx);
        });
    });
    let second = open_pair(&view, win);
    click(win, "ssh-tab-1");
    win.update(|w, cx| {
        let foreground = second.read(cx).documents[1]
            .editor
            .read(cx)
            .focus_handle(cx);
        assert!(foreground.is_focused(w));
        first.update(cx, |b, cx| {
            b.accept(Reply::Opened("/late".into(), vec![], false), w, cx);
            assert_eq!((b.documents.len(), b.active), (3, 0));
            assert_eq!(b.state.selected.as_ref(), Some(&b.documents[0].path));
        });
        assert!(foreground.is_focused(w));
        assert_eq!(second.read(cx).active, 1);
    });
    click(win, "ssh-project-tab-0");
    win.update(|w, cx| {
        let current = &first.read(cx).documents[0];
        assert!(current.editor.read(cx).focus_handle(cx).is_focused(w));
    });
}

#[gpui::test]
fn ssh_settings_keep_focus_during_late_file_open(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let ssh = open_pair(&view, win);
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            b.focus.focus(w);
            b.activate_on_open = true;
            b.begin("Opening".into(), cx);
        });
    });
    click(win, "settings");
    click(win, "settings-query");
    win.simulate_input("font");
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            b.accept(Reply::Opened("/late".into(), vec![], false), w, cx);
            assert_eq!((b.documents.len(), b.active), (3, 0));
        });
        let field = view.read(cx).settings_query.read(cx);
        assert!(field.focus_handle(cx).is_focused(w));
        assert_eq!(field.value().as_ref(), "font");
    });
    click(win, "settings");
    win.update(|w, cx| {
        assert_eq!(view.read(cx).current_ssh(), Some(&ssh));
        let current = &ssh.read(cx).documents[0];
        assert!(current.editor.read(cx).focus_handle(cx).is_focused(w));
    });
}

#[gpui::test]
fn ssh_pending_open_and_create_respect_newer_selections(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let (view, win) = workspace(cx);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for name in ["a.go", "b.go", "c.go", "d.go"] {
        fs::write(root.join(name), name).unwrap();
    }
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    // Let the worker return into its channel. Only poll it after the click.
    click(win, "ssh-open-1");
    click(win, "ssh-tab-0");
    wait(&ssh, win);
    win.update(|w, cx| {
        let b = ssh.read(cx);
        assert_eq!((b.documents.len(), b.active), (2, 0));
        assert_eq!(b.state.selected.as_ref(), Some(&b.documents[0].path));
        assert!(
            b.documents[0]
                .editor
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        );
    });
    click(win, "ssh-new-file");
    win.simulate_input("created.go");
    win.simulate_keystrokes("enter");
    click(win, "ssh-open-1");
    wait(&ssh, win);
    win.update(|w, cx| {
        let b = ssh.read(cx);
        assert_eq!((b.documents.len(), b.active), (3, 1));
        assert_eq!(b.state.selected.as_ref(), Some(&b.documents[1].path));
        assert!(
            b.documents[1]
                .editor
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        );
        assert!(!b.documents[1].editing);
        assert!(b.documents[2].path.ends_with("/created.go") && b.documents[2].editing);
    });
    for (row, field) in [("ssh-open-2", "ssh-path"), ("ssh-open-4", "ssh-filter")] {
        click(win, row);
        click(win, field);
        let selected = win.update(|w, cx| {
            let b = ssh.read(cx);
            let input = if field == "ssh-path" {
                &b.location
            } else {
                &b.filter
            };
            assert!(input.read(cx).focus_handle(cx).is_focused(w), "{field}");
            b.state.selected.clone()
        });
        wait(&ssh, win);
        win.update(|w, cx| {
            let b = ssh.read(cx);
            let input = if field == "ssh-path" {
                &b.location
            } else {
                &b.filter
            };
            assert!(input.read(cx).focus_handle(cx).is_focused(w), "{field}");
            assert_eq!(b.active, 1);
            assert_eq!(b.state.selected, selected);
        });
    }
    win.update(|_, cx| assert_eq!(ssh.read(cx).documents.len(), 5));
}

#[gpui::test]
fn ssh_line_number_preference_updates_open_editors_in_place(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let ssh = open_pair(&view, win);
    click(win, "ssh-toggle-edit");
    win.simulate_input("draft");
    win.run_until_parked();
    let editor = win.update(|_, cx| ssh.read(cx).documents[0].editor.clone());
    let gutter = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            let b = ssh.read(cx);
            b.documents[b.active]
                .editor
                .read(cx)
                .code_match_bounds(0, 0..1)[0]
                .left()
        })
    };
    let width = gutter(win);
    assert!(width > px(0.));
    for hide in [true, false] {
        click(win, "ssh-local");
        win.update(|_, cx| view.update(cx, |s, _| s.settings.hide_line_numbers = hide));
        click(win, "ssh-project-tab-0");
        for tab in ["ssh-tab-1", "ssh-tab-0"] {
            click(win, tab);
            assert_eq!(gutter(win), if hide { px(0.) } else { width });
        }
        win.update(|_, cx| {
            let doc = &ssh.read(cx).documents[0];
            assert!(doc.editor == editor && doc.dirty && doc.editing);
            assert_eq!(editor.read(cx).cursor(), 5);
            assert_eq!(editor.read(cx).value().as_ref(), "draftfirst");
        });
    }
}

#[gpui::test]
fn ssh_tab_titles_distinguish_paths_and_keep_close_visible(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let ssh = open_pair(&view, win);
    sidebar::drag(win, 480.);
    assert!(
        win.debug_bounds("ssh-tab-title-0-one/src/main.go")
            .is_some()
    );
    assert!(
        win.debug_bounds("ssh-tab-title-1-two/src/main.go")
            .is_some()
    );
    click(win, "ssh-close-1");
    win.run_until_parked();
    assert!(win.debug_bounds("ssh-tab-title-0-main.go").is_some());
    let path = format!("/{}{}provider.test.go", "a".repeat(35), "b".repeat(160));
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            b.open_buffer(path, Vec::new(), false, w, cx);
        });
    });
    win.run_until_parked();
    let short = win
        .debug_bounds("ssh-tab-title-1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa…provider.test.go")
        .unwrap();
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        let strip = win.update(|_, cx| ssh.read(cx).file_tabs_scroll.bounds());
        let tab = win.debug_bounds("ssh-document-1").unwrap();
        let name = win.debug_bounds("ssh-tab-1").unwrap();
        let close = win.debug_bounds("ssh-close-1").unwrap();
        assert!(
            strip.left() <= tab.left() && strip.right() >= tab.right(),
            "{strip:?} {tab:?}"
        );
        assert!(
            close.left() >= name.right() && close.right() <= tab.right(),
            "{close:?} {name:?}"
        );
        assert!(close.size.width >= px(16.));
        name.size.width
    };
    assert!(short.size.width <= px(390.));
    let compact = check(win);
    click(win, "ssh-local");
    win.update(|_, cx| view.update(cx, |s, _| s.settings.full_tab_names = true));
    click(win, "ssh-project-tab-0");
    assert!(check(win) > compact);
    win.simulate_resize(size(px(1300.), px(640.)));
    check(win);
    win.simulate_resize(size(px(1000.), px(640.)));
    check(win);
    click(win, "ssh-close-1");
    win.update(|_, cx| assert_eq!(ssh.read(cx).documents.len(), 1));
}
