use super::*;

#[gpui::test]
fn deep_directory_compaction_keeps_paths_and_switches_modes(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = std::path::Path::new("src/main/java/com/example/invoice");
    let file = dir.join("InvoiceCoordinator.java");
    std::fs::create_dir_all(root.join(dir)).unwrap();
    std::fs::write(root.join(&file), "class InvoiceCoordinator {}").unwrap();
    std::fs::create_dir_all(root.join("test/helpers")).unwrap();
    std::fs::write(root.join("test/helpers/item.txt"), "other").unwrap();
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, win, |s| !s.busy && !s.tree.is_empty());
    win.update(|_, cx| {
        let rows = &view.read(cx).tree;
        assert_eq!(rows[0].path, dir);
        assert_eq!(rows[0].label.as_deref(), dir.to_str());
        assert_eq!(rows[1].path, std::path::Path::new("test"));
    });
    click(win, "file-0");
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded);
    win.update(|_, cx| assert_eq!(view.read(cx).selected.as_ref(), Some(&file)));
    click(win, "collapse-all");
    click(win, "locate-active");
    win.update(|_, cx| assert_eq!(view.read(cx).tree[1].path, file));
    click(win, "change-filter");
    win.simulate_input("InvoiceCoordinator");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).tree.last().unwrap().path, file));
    click(win, "locate-active");
    for (choice, expected_depth) in [
        ("compact-folders-0", 6),
        ("compact-folders-2", 1),
        ("compact-folders-1", 1),
    ] {
        win.simulate_keystrokes("cmd-,");
        win.simulate_keystrokes("cmd-f");
        win.simulate_input("合并单子目录");
        win.run_until_parked();
        assert!(win.debug_bounds(choice).unwrap().center().y < px(900.));
        click(win, choice);
        win.update(|_, cx| {
            let settings = &view.read(cx).settings;
            assert_eq!(settings.compact_folders, choice.ends_with('2'));
            assert_eq!(settings.compact_deep_folders, choice.ends_with('1'));
        });
        win.simulate_keystrokes("escape escape");
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.selected.as_ref(), Some(&file));
            assert_eq!(
                s.tree.iter().find(|e| e.path == file).unwrap().depth,
                expected_depth
            );
            assert_eq!(s.content, "class InvoiceCoordinator {}");
        });
    }
}
