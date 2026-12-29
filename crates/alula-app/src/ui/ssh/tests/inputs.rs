use super::*;
use gpui::Focusable;

fn check_field(win: &mut VisualTestContext, id: &'static str, input: &Entity<InputState>) {
    win.update(|w, cx| input.update(cx, |i, cx| i.set_value("", w, cx)));
    win.run_until_parked();
    let field = win.debug_bounds(id).unwrap();
    let pane = win.debug_bounds("ssh-sidebar").unwrap();
    let path = id == "ssh-path";
    assert!(field.size.width >= pane.size.width - px(if path { 125. } else { 20. }));
    win.simulate_click(
        point(field.right() - px(35.), field.center().y),
        Modifiers::default(),
    );
    win.run_until_parked();
    win.update(|w, cx| assert!(input.read(cx).focus_handle(cx).is_focused(w), "{id}"));
    // A full-width wrapper can focus a collapsed input. Check the actual
    // painted caret at the end of a line longer than the widest sidebar.
    let text = "remote-directory-".repeat(8);
    win.simulate_input(&text);
    win.run_until_parked();
    win.update(|w, cx| {
        let state = input.read(cx);
        assert_eq!(state.value().as_ref(), text);
        let caret = state.caret_bounds().unwrap();
        assert!(
            field.contains(&caret.center())
                && caret.left() >= field.right() - px(if path { 32. } else { 64. }),
            "{id} field {field:?}, caret {caret:?}"
        );
        input.update(cx, |i, cx| i.set_value("", w, cx));
    });
    win.run_until_parked();
}

#[gpui::test]
fn ssh_host_search_text_area(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let ssh = new_tab(&view, win);
    wait(&ssh, win);
    let filter = win.update(|_, cx| ssh.read(cx).filter.clone());
    for width in [None, Some(230.), Some(480.), Some(314.)] {
        if let Some(width) = width {
            sidebar::drag(win, width);
        }
        check_field(win, "ssh-filter", &filter);
    }
}

#[gpui::test]
fn ssh_remote_path_and_filter_text_areas(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().canonicalize().unwrap();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/main.rs"), "").unwrap();
    fs::write(dir.join("src/lib.rs"), "").unwrap();
    let (ssh, _config) = connect_fixture(&view, win, &server, &dir, FIXTURE_HOST);
    let (location, filter) = win.update(|_, cx| {
        let browser = ssh.read(cx);
        (browser.location.clone(), browser.filter.clone())
    });
    for width in [None, Some(230.), Some(480.), Some(314.)] {
        if let Some(width) = width {
            sidebar::drag(win, width);
        }
        check_field(win, "ssh-path", &location);
        check_field(win, "ssh-filter", &filter);
    }
    click(win, "ssh-path");
    win.simulate_input("src");
    win.simulate_keystrokes("enter");
    wait(&ssh, win);
    click(win, "ssh-filter");
    win.simulate_input("main");
    win.run_until_parked();
    win.update(|_, cx| {
        let state = &ssh.read(cx).state;
        assert_eq!(Path::new(&state.dir), dir.join("src"));
        assert_eq!(state.visible.len(), 1);
        assert!(state.entries[state.visible[0]].path.ends_with("/main.rs"));
    });
}
