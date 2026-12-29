use super::super::{Confirm, NameAction};
use super::*;

fn open_menu(win: &mut VisualTestContext, row: &'static str) {
    let pos = win.debug_bounds(row).unwrap().center();
    win.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
    win.run_until_parked();
}

#[gpui::test]
fn ssh_tree_context_menu_is_scoped_to_the_clicked_row(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("src");
    let file = root.join("main.rs");
    fs::create_dir(&dir).unwrap();
    fs::write(&file, "fn main() {}").unwrap();
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);

    for (row, label, more) in [
        ("ssh-open-0", "ssh-file-name-0", "ssh-more-0"),
        ("ssh-open-1", "ssh-file-name-1", "ssh-more-1"),
    ] {
        assert!(win.debug_bounds(more).is_none());
        let row = win.debug_bounds(row).unwrap();
        let label = win.debug_bounds(label).unwrap();
        assert!(row.right() - label.right() <= px(12.));
    }
    open_menu(win, "ssh-open-0");
    assert!(win.debug_bounds("ssh-menu-download").is_none());
    click(win, "ssh-menu-copy");
    win.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            dir.to_string_lossy()
        );
        assert!(!ssh.read(cx).state.entries[0].expanded);
    });

    open_menu(win, "ssh-open-1");
    assert!(win.debug_bounds("ssh-menu-download").is_some());
    click(win, "ssh-menu-rename");
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.documents.is_empty());
        let Some(Modal::Name(NameAction::Rename(path), input)) = &s.modal else {
            panic!("missing remote rename dialog")
        };
        assert_eq!(Path::new(path), file);
        assert_eq!(input.read(cx).value().as_ref(), "main.rs");
    });
    click(win, "ssh-cancel");
    open_menu(win, "ssh-open-0");
    click(win, "ssh-menu-delete");
    win.update(|_, cx| {
        let Some(Modal::Confirm(Confirm::Delete(path, true))) = &ssh.read(cx).modal else {
            panic!("missing remote folder deletion confirmation")
        };
        assert_eq!(Path::new(path), dir);
    });
    click(win, "prompt-choice-0");

    // If siblings shared the popup, removing its owner from the visible list
    // would leave the file's menu active on the remaining directory row.
    open_menu(win, "ssh-open-1");
    let old_rename = win.debug_bounds("ssh-menu-rename").unwrap().center();
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.state.filter_rows("src");
            cx.notify();
        })
    });
    win.run_until_parked();
    win.simulate_click(old_rename, Modifiers::default());
    win.update(|_, cx| assert!(ssh.read(cx).modal.is_none()));
    assert!(dir.is_dir() && file.is_file());
}
