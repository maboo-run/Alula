use super::*;
use alula_platform::SettingsStore;
use std::path::PathBuf;

#[gpui::test]
fn project_picker_opens_ssh_without_losing_an_unsaved_local_edit(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let path = repo.path().join("a.go");
    let original = std::fs::read(&path).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("local draft");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).tools.modified));
    click(win, "add-project");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Projects));
    click(win, "open-ssh");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.active_ssh, Some(0));
        assert!(s.tools.modified);
    });
    click(win, "project-label-0");
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh.is_none() && s.tools.modified);
        assert_eq!(s.reader.read(cx).value().as_str(), "local draft");
        assert!(s.reader.read(cx).focus_handle(cx).is_focused(w));
    });
    win.simulate_input("!");
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_str(),
            "local draft!"
        )
    });
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[gpui::test]
fn remove_open_projects_without_losing_tabs_or_readding_on_restore(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = workspace(cx);
    let first = test_repo(&view, win);
    let second = test_repo(&view, win);
    let one = first.path().canonicalize().unwrap();
    let two = second.path().canonicalize().unwrap();
    let repo = alula_core::Repository::open(&two).unwrap();
    let changes = repo.snapshot().unwrap().changes;
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings_store = Some(store.clone());
            s.composer
                .update(cx, |input, cx| input.set_value("draft", w, cx));
        })
    });
    click(win, "add-project");
    let picker = win.debug_bounds("project-picker").unwrap();
    let remove = win.debug_bounds("remove-recent-1").unwrap();
    assert!(picker.contains(&remove.center()));
    click(win, "remove-recent-1");
    assert_eq!(
        store.load().unwrap().recent_projects,
        std::slice::from_ref(&two)
    );
    click(win, "remove-recent-0");
    assert!(win.debug_bounds("empty-recents").is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Projects && !s.busy);
        assert_eq!(s.projects, [one.clone(), two.clone()]);
        assert_eq!(s.root.as_ref(), Some(&two));
        assert_eq!(s.selected.as_deref(), Some(std::path::Path::new("a.go")));
        assert_eq!(s.composer.read(cx).value().as_ref(), "draft");
    });
    win.simulate_keystrokes("escape");
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy);
    click(win, "project-label-0");
    poll_until(&view, win, |s| !s.busy && s.root.as_ref() == Some(&one));
    click(win, "project-label-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.root.as_ref() == Some(&two)
    });
    assert!(win.simulate_close());
    assert!(store.load().unwrap().recent_projects.is_empty());

    let (view, win) = restore_window(cx, store.clone(), &two);
    click(win, "add-project");
    assert!(win.debug_bounds("empty-recents").is_some());
    win.simulate_click(point(px(870.), px(600.)), Modifiers::default());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None);
        assert!(s.settings.recent_projects.is_empty());
        assert_eq!(s.projects, [one, two.clone()]);
    });
    assert_eq!(repo.snapshot().unwrap().changes, changes);
    assert!(store.load().unwrap().recent_projects.is_empty());
    click(win, "add-project");
    choose_from_picker(&view, win, Some(&two));
    assert_eq!(store.load().unwrap().recent_projects, [two]);
}

fn choose_from_picker(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    selection: Option<&std::path::Path>,
) {
    let paths = selection.map(|p| vec![p.to_owned()]);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.test_picker = Some(Box::new(move |options| {
                assert!(options.files && options.directories && options.multiple);
                Ok(paths)
            }));
        })
    });
    assert_single_open_action(win);
    click(win, "add-repository");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.test_picker.is_none());
        assert!(s.overlay == Overlay::None && s.dialog == Dialog::None);
    });
}

fn assert_single_open_action(win: &mut gpui::VisualTestContext) {
    let picker = win.debug_bounds("project-picker").unwrap();
    let list = win.debug_bounds("project-list").unwrap();
    assert!(
        win.debug_bounds("open-path").is_none(),
        "separate path action still visible"
    );
    let open = win
        .debug_bounds("add-repository")
        .expect("missing system picker");
    assert!(picker.contains(&open.center()));
    let gap = open.top() - list.bottom();
    assert!(
        gap >= px(0.) && gap < open.size.height,
        "extra row before open action: {gap:?}"
    );
    assert!(picker.bottom() - open.bottom() < px(2.));
}

#[gpui::test]
fn project_tabs_stay_put_while_opening(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    assert!(win.debug_bounds("navigate-back").is_none());
    assert!(win.debug_bounds("navigate-forward").is_none());
    let first = test_repo(&view, win);
    let original = first.path().canonicalize().unwrap();
    let status = compare::git(&original, &["status", "--porcelain"]);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let positions = |win: &mut gpui::VisualTestContext| {
        win.run_until_parked();
        ["project-0", "navigate-back", "navigate-forward"]
            .map(|id| win.debug_bounds(id).unwrap().left())
    };
    for (width, git) in [(1400., true), (1000., false)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        if git {
            compare::git(&root, &["init", "-q"]);
        }
        for name in ["a.txt", "b.txt"] {
            std::fs::write(root.join(name), name).unwrap();
        }
        win.simulate_resize(size(px(width), px(800.)));
        let before = positions(win);
        click(win, "add-project");
        choose_from_picker(&view, win, Some(&root));
        // Measure the existing tab before polling the asynchronous open response.
        assert_eq!(positions(win), before, "loading at {width}px");
        click(win, "navigate-back");
        click(win, "navigate-forward");
        win.simulate_keystrokes("alt-cmd-left alt-cmd-right");
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.root.as_ref(), Some(&root));
            assert!(s.busy && !s.project_ready() && !s.content_loaded);
            assert!(s.selected.is_none() && s.session.current().is_none());
        });
        poll_until(&view, win, |s| s.project_ready() && !s.busy);
        assert_eq!(positions(win), before);
        for (id, expected) in [
            ("file-0", "a.txt"),
            ("file-1", "b.txt"),
            ("navigate-back", "a.txt"),
            ("navigate-forward", "b.txt"),
        ] {
            click(win, id);
            poll_until(&view, win, |s| s.content_loaded && s.content == expected);
        }
        click(win, "close-project-1");
        poll_until(&view, win, |s| {
            s.root.as_ref() == Some(&original) && s.content_loaded && !s.busy
        });
        assert_eq!(positions(win), before);
    }
    assert_eq!(compare::git(&original, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn project_picker_one_open_action_when_empty_and_reopened(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    click(win, "add-project");
    assert!(win.debug_bounds("empty-recents").is_some());
    choose_from_picker(&view, win, None);
    win.update(|_, cx| assert!(view.read(cx).root.is_none()));
    click(win, "add-project");
    assert_single_open_action(win);
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    click(win, "add-project");
    assert_single_open_action(win);
    win.simulate_click(point(px(870.), px(600.)), Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
}

#[gpui::test]
fn start_page_and_scrolled_picker_remove_only_history(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let paths: Vec<_> = (0..12)
        .map(|i| PathBuf::from(format!("/missing/{i}/same")))
        .collect();
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.recent_projects.clone_from(&paths);
            s.settings.favorites = vec![paths[0].clone()];
            cx.notify();
        })
    });
    win.run_until_parked();
    click(win, "remove-start-recent-0");
    click(win, "add-project");
    let list = win.debug_bounds("project-list").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-850.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    assert!(list.contains(&win.debug_bounds("remove-recent-10").unwrap().center()));
    assert_single_open_action(win);
    click(win, "remove-recent-10");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.root.is_none() && !s.busy);
        assert_eq!(s.settings.recent_projects, paths[1..11]);
        assert_eq!(s.settings.favorites, paths[..1]);
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-general");
    click(win, "clear-recent");
    click(win, "add-project");
    assert!(win.debug_bounds("empty-recents").is_some());
    assert!(win.debug_bounds("favorite-0").is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.settings.recent_projects.is_empty());
        assert_eq!(s.settings.favorites, paths[..1]);
    });
}

#[gpui::test]
fn remove_with_parked_source_draft_and_reopen_from_favorites(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let one = test_repo(&view, win);
    let two = test_repo(&view, win);
    let root = one.path().canonicalize().unwrap();
    let path = two.path().join("a.go");
    let original = std::fs::read_to_string(&path).unwrap();
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.favorites.push(root.clone());
        })
    });
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_input("draft");
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    click(win, "add-project");
    click(win, "remove-recent-1");
    click(win, "remove-recent-0");
    click(win, "favorite-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.has_any_edits(cx) && s.settings.recent_projects.is_empty());
        assert_ne!(s.root.as_ref(), Some(&root));
    });
    win.simulate_keystrokes("escape");
    click(win, "file-0");
    poll_until(&view, win, |s| s.tools.modified);
    win.update(|_, cx| {
        assert!(view.read(cx).reader.read(cx).value().contains("draft"));
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    click(win, "close-tab-0");
    assert!(has_dialog(win));
    answer_dialog(win, "放弃修改");
    win.run_until_parked();
    click(win, "add-project");
    click(win, "favorite-0");
    poll_until(&view, win, |s| !s.busy && s.root.as_ref() == Some(&root));
    win.update(|_, cx| assert_eq!(view.read(cx).settings.recent_projects, [root]));
}

#[gpui::test]
fn plain_folder_without_index(cx: &mut TestAppContext) {
    use std::{fs, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("普通 文件夹");
    fs::create_dir(&root).unwrap();
    let store = SettingsStore::new(dir.path().join("settings.json"));
    let (view, win) = workspace(cx);
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings_store = Some(store.clone());
            s.settings.git_executable = Some(root.join("missing-git"));
            s.settings.restore_reading = true;
            s.request_open(root.clone(), w, cx);
        })
    });
    poll_until(&view, win, |s| !s.busy);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.projects, std::slice::from_ref(&root), "{}", s.status);
        assert!(s.files.is_empty() && s.snapshot.is_none());
        assert!(s.index_path.is_none() && !s.indexing);
    });
    assert!(win.debug_bounds("start-search").is_some());
    assert!(win.debug_bounds("branch-picker").is_none());
    assert!(win.debug_bounds("start-git").is_none());
    let track = win.debug_bounds("sidebar-track").unwrap();
    let bookmarks = win.debug_bounds("bookmarks").unwrap();
    assert_eq!(bookmarks.right(), track.right() - px(2.));
    assert_eq!(bookmarks.left(), track.center().x);
    let file = root.join("src/a.txt");
    fs::create_dir_all(root.join("src/.git")).unwrap();
    fs::write(root.join("src/.git/config"), "folder_token").unwrap();
    fs::write(&file, "folder_token\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), root.join("outside")).unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy);
    win.update(|_, cx| assert_eq!(&*view.read(cx).files, &[PathBuf::from("src/a.txt")]));
    click(win, "bookmarks");
    click(win, "code");
    click(win, "file-0");
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded);
    assert!(win.debug_bounds("blame").is_none());
    let pos =
        win.update(|_, cx| view.read(cx).reading.bounds[0].get().origin + point(px(10.), px(8.)));
    win.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
    assert!(win.debug_bounds("menu-bookmark").is_some());
    assert!(win.debug_bounds("menu-history-lines").is_none());
    assert!(win.debug_bounds("menu-blame").is_none());
    win.simulate_keystrokes("escape");
    click(win, "search-project");
    win.simulate_input("folder_token");
    win.run_until_parked();
    win.executor().advance_clock(Duration::from_millis(180));
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.update(|_, cx| assert_eq!(view.read(cx).search_hits.len(), 1));
    win.simulate_keystrokes("escape");
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("after save");
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| {
        !s.busy && !s.tools.modified && s.automatic_refresh.is_none()
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), "after save");
    win.simulate_keystrokes("cmd-k");
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert!(s.dialog == Dialog::None && s.attribution.is_none());
            s.dispatch_shortcut("rebuildIndex", w, cx);
            assert!(s.index_path.is_none() && !s.indexing && !s.index_ready);
            assert_eq!(s.index_generation, 0);
            s.settings.git_executable = None;
        })
    });
    assert!(!dir.path().join("indexes").exists());
    assert!(!root.join(".git").exists());
    let _repo = test_repo(&view, win);
    poll_until(&view, win, |s| s.index_ready);
    click(win, "project-label-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.root.as_ref() == Some(&root)
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.snapshot.is_none() && s.index_path.is_none() && !s.index_ready && !s.indexing);
        assert_eq!(s.content, "after save");
        assert_eq!(
            s.selected.as_deref(),
            Some(std::path::Path::new("src/a.txt"))
        );
    });
    assert!(win.simulate_close());
    let saved = store.load().unwrap();
    assert_eq!(saved.active_project.as_ref(), Some(&root));
    assert!(saved.recent_projects.contains(&root));
    let (view, win) = restore_window(cx, store, &root);
    fs::write(root.join("added.txt"), "new").unwrap();
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert!(s.snapshot.is_none() && s.index_path.is_none());
            assert_eq!(s.content, "after save");
            s.last_refresh = std::time::Instant::now() - Duration::from_secs(61);
            s.poll(w, cx);
            assert!(s.automatic_refresh.is_some() && !s.busy);
        })
    });
    poll_until(&view, win, |s| s.automatic_refresh.is_none());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.files.len(), 2);
        assert_eq!(s.content, "after save");
        assert_eq!(s.index_generation, 0);
    });
}

fn restore_window<'a>(
    cx: &'a mut TestAppContext,
    store: SettingsStore,
    root: &std::path::Path,
) -> (gpui::Entity<Workspace>, &'a mut gpui::VisualTestContext) {
    let mut reopened = None;
    let (_, win) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Workspace::with_store(None, Some(store), w, cx));
        v.read(cx).focus_handle(cx).focus(w);
        reopened = Some(v.clone());
        Root::new(v, w, cx)
    });
    let view = reopened.unwrap();
    win.simulate_resize(size(px(1400.), px(900.)));
    poll_until(&view, win, |s| {
        s.content_loaded && s.root.as_deref() == Some(root)
    });
    (view, win)
}

#[gpui::test]
fn alula_drag_tabs_by_path(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    let (view, win) = workspace(cx);
    let first = test_repo(&view, win);
    let second = test_repo(&view, win);
    let one = first.path().canonicalize().unwrap();
    let two = second.path().canonicalize().unwrap();
    let drag = |win: &mut gpui::VisualTestContext, src: &'static str, dst: &'static str| {
        let a = win.debug_bounds(src).unwrap().center();
        let b = win.debug_bounds(dst).unwrap().center();
        let left = MouseButton::Left;
        win.simulate_mouse_down(a, left, Modifiers::default());
        win.simulate_mouse_move(a + point(px(8.), px(0.)), Some(left), Modifiers::default());
        win.simulate_mouse_move(b, Some(left), Modifiers::default());
        win.simulate_mouse_up(b, left, Modifiers::default());
        win.run_until_parked();
    };
    let store_dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(store_dir.path().join("settings.json"));
    win.update(|_, cx| view.update(cx, |s, _| s.settings_store = Some(store.clone())));
    drag(win, "project-label-1", "project-label-0");
    win.update(|_, cx| {
        assert_eq!(view.read(cx).projects, [one.clone(), two.clone()]);
        assert_eq!(view.read(cx).root.as_ref(), Some(&two));
    });
    win.update(|_, cx| view.update(cx, |s, _| s.settings.preview_on_click = false));
    drag(win, "file-0", "start-search");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.selected.as_ref().unwrap().ends_with("b.go")
    });
    drag(win, "tab-container-0", "tab-container-1");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.reading.tabs.paths(),
            [PathBuf::from("b.go"), PathBuf::from("a.go")]
        );
        assert!(s.selected.as_ref().unwrap().ends_with("b.go"));
    });
    let pin = win.debug_bounds("project-label-1").unwrap().center();
    win.simulate_mouse_down(pin, MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(pin, MouseButton::Right, Modifiers::default());
    win.simulate_keystrokes("down enter");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).pinned_projects.contains(&two)));
    drag(win, "project-label-0", "project-label-1");
    assert!(win.simulate_close());
    let (view, win) = restore_window(cx, store, &two);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.projects, [two.clone(), one]);
        assert!(s.pinned_projects.contains(&two));
        assert_eq!(
            s.reading.tabs.paths(),
            [PathBuf::from("b.go"), PathBuf::from("a.go")]
        );
    });
}

#[gpui::test]
fn alula_path_open_and_drop(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path().canonicalize().unwrap();
    let sub = root.join("目录 A");
    std::fs::create_dir(&sub).unwrap();
    let md = sub.join("说明.md");
    std::fs::write(&md, "# 你好").unwrap();
    let other = tempfile::tempdir().unwrap();
    let folder = other.path().canonicalize().unwrap();
    click(win, "add-project");
    choose_from_picker(&view, win, Some(&folder));
    poll_until(&view, win, |s| s.plain_folder && !s.busy);
    click(win, "add-project");
    choose_from_picker(&view, win, Some(&md));
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.root.as_ref(), Some(&root));
        assert_eq!(
            s.selected.as_deref(),
            Some(std::path::Path::new("目录 A/说明.md"))
        );
        assert_eq!(s.content, "# 你好");
    });
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-down");
    win.simulate_input("草稿");
    let drop_paths = |win: &mut gpui::VisualTestContext, paths: &[PathBuf]| {
        win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(paths, w, cx)));
        win.run_until_parked();
    };
    drop_paths(win, std::slice::from_ref(&folder));
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified && s.root.as_ref() == Some(&root));
    });
    drop_paths(
        win,
        &[root.join("a.go"), root.join("b.go"), root.join("a.go")],
    );
    poll_until(&view, win, |s| {
        s.content_loaded && s.selected.as_ref().unwrap().ends_with("b.go")
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.tabs.paths().len(), 3);
        assert!(
            s.tools
                .drafts
                .contains_key(std::path::Path::new("目录 A/说明.md"))
        );
    });
    drop_paths(win, std::slice::from_ref(&md));
    poll_until(&view, win, |s| s.content_loaded && s.tools.modified);
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_str(), "# 你好草稿"));
    assert_eq!(std::fs::read_to_string(md).unwrap(), "# 你好");
    let git = alula_core::Repository::open(&root).unwrap();
    assert!(
        git.snapshot()
            .unwrap()
            .changes
            .iter()
            .all(|c| c.index == '?')
    );
}

#[gpui::test]
fn alula_tab_slot_before_drop_and_cancel(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.preview_on_click = false;
            s.settings.reduced_motion = true;
        })
    });
    for id in ["file-0", "file-1"] {
        click(win, id);
        poll_until(&view, win, |s| s.content_loaded && !s.busy);
    }
    use crate::ui::tabs::drag::WINDOW_DRAGS;
    WINDOW_DRAGS.take();
    let (src, dst, slot) = ("tab-container-1", "tab-container-0", "file-drop-slot");
    let original = win.update(|_, cx| {
        let s = view.read(cx);
        (s.projects.clone(), s.reading.tabs.paths().to_vec())
    });
    let a = win.debug_bounds(src).unwrap();
    let b = win.debug_bounds(dst).unwrap();
    win.simulate_mouse_down(a.center(), Left, Modifiers::default());
    win.simulate_mouse_move(
        a.center() - point(px(9.), px(0.)),
        Some(Left),
        Modifiers::default(),
    );
    win.simulate_mouse_move(b.center(), Some(Left), Modifiers::default());
    win.run_until_parked();
    let gap = win
        .debug_bounds(slot)
        .unwrap_or_else(|| panic!("no placeholder for {src}"));
    assert!(
        (gap.left() - b.left()).abs() < px(2.) && (gap.size.width - a.size.width).abs() < px(2.),
        "{a:?} {b:?} {gap:?}"
    );
    assert!(win.debug_bounds(dst).unwrap().left() >= gap.right());
    win.simulate_mouse_move(a.center(), Some(Left), Modifiers::default());
    win.run_until_parked();
    assert!((win.debug_bounds(slot).unwrap().left() - a.left()).abs() < px(2.));
    win.simulate_mouse_move(b.center(), Some(Left), Modifiers::default());
    win.simulate_keystrokes("escape");
    win.simulate_mouse_up(b.center(), Left, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!cx.has_active_drag());
        assert_eq!(s.projects, original.0);
        assert_eq!(s.reading.tabs.paths(), original.1);
    });
    assert_eq!(WINDOW_DRAGS.take(), 0);
}

#[gpui::test]
fn alula_drag_tabs_keep_the_press_origin(cx: &mut TestAppContext) {
    use crate::ui::tabs::drag::WINDOW_DRAGS;
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let _a = test_repo(&view, win);
    let _b = test_repo(&view, win);
    let region = win
        .debug_bounds("window-drag-space")
        .expect("explicit empty title area");
    for id in ["project-0", "project-1", "add-project"] {
        assert!(win.debug_bounds(id).unwrap().right() <= region.left());
    }
    let blank = region.center();
    let original = win.update(|_, cx| view.read(cx).projects.clone());
    let options = crate::window_options(Default::default());
    assert!(options.is_movable);
    if cfg!(target_os = "macos") {
        assert!(options.titlebar.unwrap().appears_transparent);
        let bar = win.debug_bounds("workspace-toolbar").unwrap();
        assert_eq!(bar.top(), px(0.));
        assert!(bar.size.height <= px(45.));
        for id in ["project-0", "project-1", "add-project", "sidebar-toggle"] {
            assert!(bar.contains(&win.debug_bounds(id).unwrap().center()));
        }
    }
    let first = win.debug_bounds("project-label-0").unwrap().center();
    let second = win.debug_bounds("project-label-1").unwrap().center();
    let offset = point(px(9.), px(0.));
    WINDOW_DRAGS.take();
    for (start, end) in [
        (first, second),
        (second, first),
        (first, blank),
        (first, first + offset),
    ] {
        win.simulate_mouse_down(start, Left, Modifiers::default());
        for pos in [start + offset, blank, end] {
            win.simulate_mouse_move(pos, Some(Left), Modifiers::default());
            win.run_until_parked();
            win.update(|_, cx| {
                assert!(!cx.has_active_drag() && view.read(cx).tab_move.is_none());
            });
            assert!(win.debug_bounds("project-drop-slot").is_none());
        }
        win.simulate_mouse_up(end, Left, Modifiers::default());
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.projects, original);
            assert_eq!(s.root.as_ref(), original.last());
        });
        assert_eq!(WINDOW_DRAGS.take(), 0);
    }
    click(win, "project-label-0");
    poll_until(&view, win, |s| {
        !s.busy && s.root.as_ref() == original.first()
    });
    click(win, "project-label-1");
    poll_until(&view, win, |s| {
        !s.busy && s.root.as_ref() == original.last()
    });
    click(win, "add-project");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Projects));
    win.simulate_keystrokes("escape");
    super::git_return::click_twice(win, "window-drag-space");
    win.update(|w, _| w.toggle_fullscreen());
    click(win, "window-drag-space");
    win.update(|w, _| w.toggle_fullscreen());
    assert_eq!(WINDOW_DRAGS.take(), 0);
    win.simulate_mouse_down(blank, Left, Modifiers::default());
    let label = win.debug_bounds("project-label-0").unwrap().center();
    win.simulate_mouse_move(label, Some(Left), Modifiers::default());
    win.simulate_mouse_up(label, Left, Modifiers::default());
    win.run_until_parked();
    assert_eq!(WINDOW_DRAGS.take(), usize::from(cfg!(target_os = "macos")));
    win.update(|_, cx| assert_eq!(view.read(cx).projects, original));
}

#[gpui::test]
fn alula_tab_slot_animation_and_outside_release(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.preview_on_click = false));
    for id in ["file-0", "file-1"] {
        click(win, id);
        poll_until(&view, win, |s| s.content_loaded && !s.busy);
    }
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = false));
    let paths = win.update(|_, cx| view.read(cx).reading.tabs.paths().to_vec());
    let a = win.debug_bounds("tab-container-1").unwrap();
    let b = win.debug_bounds("tab-container-0").unwrap();
    win.simulate_mouse_down(a.center(), Left, Modifiers::default());
    win.simulate_mouse_move(b.center(), Some(Left), Modifiers::default());
    win.run_until_parked();
    let slot = win.debug_bounds("file-drop-slot").unwrap();
    assert!((slot.left() - b.left()).abs() < px(2.));
    let early = win.debug_bounds("tab-container-0").unwrap();
    let frame = |win: &mut gpui::VisualTestContext, ms| {
        win.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        win.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        win.run_until_parked();
        win.debug_bounds("tab-container-0").unwrap().left()
    };
    let middle = frame(win, 25);
    let end = frame(win, 180);
    if !alula_platform::prefers_reduced_motion() {
        assert!(
            early.left() < middle && middle < end,
            "{:?} {middle:?} {end:?}",
            early.left()
        );
    }
    assert!(end >= slot.right());
    let away = point(px(920.), px(420.));
    win.simulate_mouse_move(away, Some(Left), Modifiers::default());
    win.simulate_mouse_up(away, Left, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        assert_eq!(view.read(cx).reading.tabs.paths(), paths);
        assert!(!cx.has_active_drag());
        assert!(view.read(cx).tab_move.is_none());
    });
}

#[gpui::test]
fn alula_tab_slot_scroll_and_drop_at_edge(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let files: Vec<_> = (0..10)
        .map(|i| {
            let file = repo
                .path()
                .join(format!("document-with-a-long-name-{i}.md"));
            std::fs::write(&file, "a note").unwrap();
            file
        })
        .collect();
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.reduced_motion = true;
            s.settings.wrap_tabs = false;
            s.open_paths(&files, w, cx);
        })
    });
    poll_until(&view, win, |s| s.content_loaded && !s.busy);
    click(win, "open-file-list");
    click(win, "file-list-item-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.reading.tabs.paths().first() == s.selected.as_ref()
    });
    let original = win.update(|_, cx| view.read(cx).reading.tabs.paths()[0].clone());
    let area = win.debug_bounds("file-tabs").unwrap();
    let a = win.debug_bounds("tab-container-0").unwrap().center();
    let edge = point(area.right() - px(3.), a.y);
    win.simulate_mouse_down(a, Left, Modifiers::default());
    win.simulate_mouse_move(a + point(px(10.), px(0.)), Some(Left), Modifiers::default());
    for _ in 0..4 {
        win.simulate_mouse_move(edge, Some(Left), Modifiers::default());
        win.run_until_parked();
    }
    win.update(|_, cx| assert!(view.read(cx).file_tabs_scroll.offset().x < px(0.)));
    win.simulate_mouse_up(edge, Left, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_ne!(s.reading.tabs.paths()[0], original);
    });
}

#[gpui::test]
fn welcome_aligns_names_and_paths_and_keeps_actions_reachable(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let open = win.debug_bounds("start-open").unwrap();
    let logo = win.debug_bounds("alula-logo").unwrap();
    let title = win.debug_bounds("start-title").expect("title beside icon");
    assert!(logo.right() < title.left() && logo.bottom() <= open.top());
    assert!(logo.size.width <= px(60.) && title.center().y < logo.bottom());
    assert!(open.size.width >= px(340.));
    assert_eq!(open.size.height, px(32.));
    win.simulate_click(
        point(open.left() - px(12.), open.center().y),
        Modifiers::default(),
    );
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            assert!(s.root.is_none() && s.test_picker.is_none());
            s.test_picker = Some(Box::new(|opts| {
                assert!(opts.files && opts.directories && opts.multiple);
                Ok(None)
            }));
        })
    });
    click(win, "start-open");
    win.run_until_parked();
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            assert!(s.test_picker.is_none() && s.root.is_none());
            s.settings.recent_projects = (0..6)
                .map(|i| {
                    PathBuf::from(format!(
                        "/workspace/长路径/{i}/同名项目-{}",
                        "abc".repeat(20)
                    ))
                })
                .collect();
            cx.notify();
        })
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-appearance");
    click(win, "theme-2");
    win.simulate_keystrokes("escape");
    click(win, "start-all");
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Projects));
    assert!(win.debug_bounds("recent-5").is_some());
    win.simulate_keystrokes("escape");
    for (width, height) in [(1400., 900.), (1000., 640.), (632., 340.)] {
        win.simulate_resize(size(px(width), px(height)));
        win.run_until_parked();
        let open = win.debug_bounds("start-open").unwrap();
        let area = win.debug_bounds("start-scroll").unwrap();
        let row = win.debug_bounds("start-recent-0").unwrap();
        let name = win.debug_bounds("start-recent-name-0").unwrap();
        let parent = win.debug_bounds("start-recent-path-0").unwrap();
        let remove = win.debug_bounds("remove-start-recent-0").unwrap();
        assert!(area.contains(&open.center()) && open.bottom() < row.top());
        assert_eq!(open.left(), row.left());
        assert_eq!(open.right(), row.right());
        assert_eq!(name.left(), parent.left());
        assert!(
            name.bottom() <= parent.top() && parent.bottom() <= row.bottom(),
            "{area:?} {name:?} {parent:?} {row:?} {remove:?}"
        );
        assert!(name.right() < remove.left() && row.contains(&remove.center()));
        assert!(row.left() >= area.left() && row.right() <= area.right());
    }
    let area = win.debug_bounds("start-scroll").unwrap();
    win.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-850.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let last = win.debug_bounds("remove-start-recent-4").unwrap();
    assert!(area.contains(&last.center()));
    click(win, "remove-start-recent-4");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.root.is_none() && !s.busy);
        assert_eq!(s.settings.recent_projects.len(), 5);
        assert!(
            s.settings.recent_projects[4]
                .to_string_lossy()
                .contains("/5/")
        );
    });
}

#[gpui::test]
fn welcome_reopens_the_selected_project_after_close(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path().canonicalize().unwrap();
    let status = compare::git(&root, &["status", "--porcelain"]);
    for target in ["start-recent-path-0", "start-recent-name-0"] {
        click(win, "close-project-0");
        poll_until(&view, win, |s| s.root.is_none() && !s.busy);
        click(win, target);
        poll_until(&view, win, |s| {
            s.root.as_ref() == Some(&root) && s.project_ready() && !s.busy
        });
    }
    assert_eq!(compare::git(&root, &["status", "--porcelain"]), status);
}
