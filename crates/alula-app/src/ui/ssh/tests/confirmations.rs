use super::super::Confirm;
use super::*;

#[gpui::test]
fn remote_confirmation_scrolls_and_defaults_to_cancel(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let ssh = new_tab(&view, win);
    let path = format!("/{}module.go", "nested-folder/".repeat(80));
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            b.state.alias = "demo".into();
            b.open_buffer(path.clone(), b"source".to_vec(), false, w, cx);
            b.toggle_edit(w, cx);
        });
    });
    win.run_until_parked();
    win.simulate_input("draft");
    win.run_until_parked();
    click(win, "ssh-close-0");
    let body = win.debug_bounds("prompt-body").unwrap();
    let button = win.debug_bounds("prompt-choice-1").unwrap();
    let text = win.debug_bounds("prompt-detail").unwrap();
    assert!(text.size.height > body.size.height, "{text:?} {body:?}");
    assert!(body.bottom() < button.top());
    win.simulate_event(ScrollWheelEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-125.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert!(win.debug_bounds("prompt-detail").unwrap().top() < text.top());
    assert_eq!(win.debug_bounds("prompt-choice-1").unwrap(), button);
    win.simulate_keystrokes("enter");
    win.run_until_parked();
    win.update(|_, cx| {
        let b = ssh.read(cx);
        assert!(b.modal.is_none());
        assert!(b.documents[0].dirty && b.documents[0].path == path);
    });
    click(win, "ssh-close-0");
    win.simulate_keystrokes("right enter");
    win.run_until_parked();
    win.update(|_, cx| assert!(ssh.read(cx).documents.is_empty()));
}

#[gpui::test]
fn remote_delete_requires_a_deliberate_choice(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let file = root.join("selected.txt");
    fs::write(&file, "keep").unwrap();
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    for key in ["escape", "enter", "tab enter"] {
        win.update(|w, cx| {
            ssh.update(cx, |b, cx| {
                b.confirm(
                    Confirm::Delete(file.to_string_lossy().into_owned(), false),
                    w,
                    cx,
                );
            })
        });
        win.run_until_parked();
        win.simulate_keystrokes(key);
        wait(&ssh, win);
        win.update(|_, cx| assert!(ssh.read(cx).modal.is_none()));
        assert_eq!(file.is_file(), key != "tab enter");
    }
}
