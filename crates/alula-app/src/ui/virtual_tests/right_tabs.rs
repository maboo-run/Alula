use super::{compare::git, git_return::click_twice, *};
use gpui::{MouseButton, VisualTestContext};
use std::{fs, path::Path};

fn open_pair(view: &gpui::Entity<Workspace>, win: &mut VisualTestContext) -> tempfile::TempDir {
    let repo = test_repo(view, win);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.right_tabs = true;
            s.settings.new_file_double = true;
            s.settings.reduced_motion = true;
        })
    });
    click(win, "file-0");
    poll_until(view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    let panel = win.debug_bounds("right-file-tabs").unwrap();
    let keep = win.debug_bounds("keep-tab-0").unwrap();
    let viewport = win.update(|w, _| w.viewport_size());
    assert!(
        panel.contains(&keep.center()) && panel.right() <= viewport.width,
        "panel {panel:?}, keep {keep:?}, viewport {viewport:?}"
    );
    click(win, "keep-tab-0");
    win.update(|_, cx| assert!(!view.read(cx).reading.tabs.is_preview(Path::new("a.go"))));
    click(win, "file-1");
    poll_until(view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    let first = win.debug_bounds("tab-container-0").unwrap();
    let second = win.debug_bounds("tab-container-1").unwrap();
    assert!(panel.contains(&first.center()) && panel.contains(&second.center()));
    assert!(first.bottom() <= second.top() && first.left() == second.left());
    let keep = win.debug_bounds("keep-tab-1").unwrap();
    assert!(
        second.contains(&keep.center())
            && keep.right() <= win.debug_bounds("close-tab-1").unwrap().left()
    );
    repo
}

fn tab_menu(win: &mut VisualTestContext, id: &'static str) {
    let position = win.debug_bounds(id).unwrap().center();
    win.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    win.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    win.run_until_parked();
    assert!(win.debug_bounds("tab-close").is_some());
}

fn advance(win: &mut VisualTestContext, ms: u64) {
    win.executor()
        .advance_clock(std::time::Duration::from_millis(ms));
    win.update(|w, _| w.refresh());
    win.run_until_parked();
}

fn move_to(win: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    win.simulate_mouse_move(at, None, Modifiers::default());
    win.run_until_parked();
}

fn resize_tabs(win: &mut VisualTestContext, delta: f32, cancel: bool) {
    let start = win.debug_bounds("right-tabs-resize").unwrap().center();
    let end = start - point(px(delta), px(0.));
    win.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    for at in [start - point(px(delta / 2.), px(0.)), end] {
        win.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::default());
        win.run_until_parked();
    }
    if cancel {
        win.simulate_keystrokes("escape");
    }
    win.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    win.run_until_parked();
}

#[gpui::test]
fn right_tabs_resize_preserves_width_draft_and_tree(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = open_pair(&view, win);
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    win.update(|_, cx| view.update(cx, |s, _| s.settings_store = Some(store.clone())));
    let before = git(repo.path(), &["status", "--porcelain"]);
    // Remount the file tree at the saved width after the initial test surface resize.
    win.simulate_keystrokes("cmd-1 cmd-1");
    click(win, "source-lock");
    win.simulate_input("draft ");
    poll_until(&view, win, |s| s.tools.modified);
    let measure = |win: &mut VisualTestContext| {
        win.run_until_parked();
        let panel = win.debug_bounds("right-file-tabs").unwrap();
        let tree = win.debug_bounds("sidebar-pane").unwrap();
        let reader = win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.tools.modified && s.tools.editing);
            assert!(s.reader.read(cx).value().starts_with("draft "));
            assert_eq!(s.reader.read(cx).cursor(), 6);
            s.reading.bounds[0].get()
        });
        assert!(reader.right() <= panel.left());
        assert!(panel.contains(&win.debug_bounds("close-tab-1").unwrap().center()));
        (panel.size.width, tree.size.width, reader.size.width)
    };
    let (width, tree, body) = measure(win);
    resize_tabs(win, 100., false);
    assert_eq!(measure(win), (width + px(100.), tree, body - px(100.)));
    assert_eq!(px(store.load().unwrap().right_tabs_width), width + px(100.));
    resize_tabs(win, -80., true);
    assert_eq!(measure(win).0, width + px(100.));
    resize_tabs(win, -40., false);
    let saved = measure(win);
    assert_eq!(saved.0, width + px(60.));
    reader::resize_scroll_panes(win, 820.);
    let narrow = measure(win);
    assert!(narrow.0 < saved.0, "{narrow:?} vs {saved:?}");
    reader::resize_scroll_panes(win, 1400.);
    for _ in 0..2 {
        win.simulate_keystrokes("cmd-1 cmd-1");
        assert_eq!(measure(win), saved);
    }
    assert_eq!(px(store.load().unwrap().right_tabs_width), saved.0);
    reader::resize_scroll_panes(win, 1600.);
    resize_tabs(win, -180., false);
    assert_eq!(measure(win).0, px(180.));
    resize_tabs(win, 440., false);
    assert_eq!(measure(win).0, px(520.));
    assert_eq!(store.load().unwrap().right_tabs_width, 520.);
    reader::resize_scroll_panes(win, 820.);
    click(win, "right-tabs-resize");
    assert_eq!(store.load().unwrap().right_tabs_width, 520.);
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), before);
}

#[gpui::test]
fn right_tabs_stay_docked_through_left_sidebar_animation(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let _repo = open_pair(&view, win);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = false));
    let panel = win.debug_bounds("right-file-tabs").unwrap();
    let reader =
        |win: &mut VisualTestContext| win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let docked = reader(win);
    let check = |win: &mut VisualTestContext, ms| {
        advance(win, ms);
        let pane = reader(win);
        assert_eq!(pane.right(), docked.right());
        assert_eq!(win.debug_bounds("right-file-tabs").unwrap(), panel);
        pane.left()
    };
    click(win, "sidebar-toggle");
    let closing = check(win, 95);
    let closed = check(win, 200);
    assert!(closed < closing && closing < docked.left());
    click(win, "tab-container-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });

    // Explicit focus mode can still hide and restore the right dock on its own.
    win.simulate_keystrokes("shift-cmd-f12");
    advance(win, 95);
    let half = reader(win).right();
    advance(win, 200);
    assert!(docked.right() < half && half < reader(win).right());
    win.simulate_keystrokes("shift-cmd-f12");
    assert_eq!(check(win, 200), closed);

    win.simulate_keystrokes("cmd-1");
    let opening = check(win, 95);
    assert!(closed < opening && opening < check(win, 200));
}

#[gpui::test]
fn right_tabs_pin_button_keeps_the_hovered_list_and_draft(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = open_pair(&view, win);
    let before = git(repo.path(), &["status", "--porcelain"]);
    let dir = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(dir.path().join("settings.json"));
    win.update(|_, cx| view.update(cx, |s, _| s.settings_store = Some(store.clone())));
    click(win, "source-lock");
    win.simulate_input("draft ");
    poll_until(&view, win, |s| s.tools.modified);
    resize_tabs(win, -50., false);
    let reader = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.tools.modified && s.tools.editing);
            assert!(s.reader.read(cx).value().starts_with("draft "));
            assert_eq!(s.reader.read(cx).cursor(), 6);
            s.reading.bounds[0].get()
        })
    };
    let docked = reader(win);
    let panel = win.debug_bounds("right-file-tabs").unwrap();
    let pin = win.debug_bounds("right-tabs-pin").unwrap();
    assert!(panel.contains(&pin.center()));
    assert!(pin.right() <= win.debug_bounds("open-file-list").unwrap().left());
    for _ in 0..2 {
        move_to(win, pin.center());
        click(win, "right-tabs-pin");
        advance(win, 400);
        assert!(store.load().unwrap().right_tabs_auto_hide);
        assert_eq!(win.debug_bounds("right-file-tabs").unwrap(), panel);
        assert!(reader(win).size.width > docked.size.width + px(150.));
        move_to(win, docked.center());
        advance(win, 300);
        win.update(|_, cx| assert!(view.read(cx).right_tabs.idle_hidden()));
        let edge = win.debug_bounds("right-tabs-edge").unwrap();
        move_to(win, edge.center());
        advance(win, 150);
        move_to(win, pin.center());
        click(win, "right-tabs-pin");
        move_to(win, docked.center());
        advance(win, 400);
        assert_eq!(reader(win), docked);
        assert_eq!(win.debug_bounds("right-file-tabs").unwrap(), panel);
        let saved = store.load().unwrap();
        assert!(!saved.right_tabs_auto_hide);
        assert_eq!(saved.right_tabs_width, 180.);
    }
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), before);
}

#[gpui::test]
fn right_tabs_pin_shortcut_respects_layout_menu_drag_and_empty_list(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = open_pair(&view, win);
    let key = "ctrl-alt-9";
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings
                .shortcuts
                .insert("toggleRightTabsPin".into(), key.into());
            s.save_settings();
        })
    });
    let auto = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| view.read(cx).settings.right_tabs_auto_hide)
    };
    click(win, "open-file-list");
    win.simulate_keystrokes(key);
    assert!(!auto(win));
    win.simulate_keystrokes("escape");
    let handle = win.debug_bounds("right-tabs-resize").unwrap().center();
    move_to(win, handle);
    win.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
    win.simulate_keystrokes(key);
    assert!(!auto(win));
    win.simulate_mouse_up(handle, MouseButton::Left, Modifiers::default());
    // The right edge and its pin remain interactive with the project tree closed.
    win.simulate_keystrokes("cmd-1 ctrl-alt-9");
    assert!(auto(win));
    let edge = win.debug_bounds("right-tabs-edge").unwrap();
    move_to(win, edge.center());
    advance(win, 180);
    click(win, "right-tabs-pin");
    assert!(!auto(win));
    win.simulate_keystrokes("cmd-1");

    click(win, "close-tab-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    click(win, "close-tab-0");
    poll_until(&view, win, |s| {
        s.reading.tabs.paths().is_empty() && s.selected.is_none()
    });
    win.simulate_keystrokes(key);
    assert!(auto(win));
    let edge = win.debug_bounds("right-tabs-edge").unwrap();
    move_to(win, edge.center());
    advance(win, 150);
    click(win, "right-tabs-pin");
    assert!(!auto(win));
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-files");
    click(win, "tab-placement-0");
    win.simulate_keystrokes("escape ctrl-alt-9");
    assert!(!auto(win));
    win.update(|_, cx| assert!(!view.read(cx).settings.right_tabs));
}

#[gpui::test]
fn right_tabs_hover_slides_without_moving_the_document(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = open_pair(&view, win);
    let reader = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| view.read(cx).reading.bounds[0].get())
    };
    let docked = reader(win);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.right_tabs_auto_hide = true;
            s.settings.reduced_motion = false;
            cx.notify();
        })
    });
    let wide = reader(win);
    assert!(wide.size.width > docked.size.width + px(160.));
    let edge = win.debug_bounds("right-tabs-edge").unwrap();
    assert!(edge.left() >= wide.right());
    let panel = |win: &mut VisualTestContext| win.debug_bounds("right-file-tabs").unwrap();
    // Pressing and dragging past the edge must cancel a pending reveal.
    move_to(win, edge.center());
    win.simulate_mouse_down(edge.center(), MouseButton::Left, Modifiers::default());
    win.simulate_mouse_move(wide.center(), Some(MouseButton::Left), Modifiers::default());
    advance(win, 330);
    win.update(|_, cx| assert!(view.read(cx).right_tabs.idle_hidden()));
    win.simulate_mouse_up(wide.center(), MouseButton::Left, Modifiers::default());
    move_to(win, wide.center());
    move_to(win, edge.center());
    advance(win, 40);
    move_to(win, wide.center());
    advance(win, 400);
    win.update(|_, cx| assert!(view.read(cx).right_tabs.idle_hidden()));
    assert_eq!(reader(win), wide);
    let window_edge = win.update(|w, _| point(w.viewport_size().width - px(1.), edge.center().y));
    move_to(win, window_edge);
    advance(win, 150);
    advance(win, 80);
    let half = panel(win);
    assert!(
        half.left() < edge.right() && half.right() > edge.right(),
        "{half:?}"
    );
    assert_eq!(reader(win), wide);
    advance(win, 200);
    let open = panel(win);
    assert_eq!(open.right(), edge.right());
    assert_eq!(open.size.width, half.size.width);
    move_to(win, open.center());
    resize_tabs(win, 54., false);
    assert_eq!(panel(win).size.width, open.size.width + px(54.));
    assert_eq!(reader(win), wide);
    click(win, "tab-container-0");
    poll_until(&view, win, |s| s.content.contains("func run"));
    assert_eq!(reader(win), wide);
    move_to(win, wide.center());
    advance(win, 220);
    advance(win, 70);
    let closing = panel(win);
    assert!(closing.right() > edge.right());
    move_to(win, edge.center());
    advance(win, 240);
    assert_eq!(panel(win).right(), edge.right());
    move_to(win, wide.center());
    advance(win, 250);
    advance(win, 220);
    assert_eq!(reader(win), wide);
    win.update(|_, cx| assert!(view.read(cx).right_tabs.idle_hidden()));
}

#[gpui::test]
fn right_tabs_hover_keeps_menus_and_drag_until_release(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = open_pair(&view, win);
    let before = git(repo.path(), &["status", "--porcelain"]);
    click(win, "right-tabs-pin");
    let outside = win.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    move_to(win, outside);
    advance(win, 300);
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let edge = win.debug_bounds("right-tabs-edge").unwrap();
    let reveal = |win: &mut VisualTestContext| {
        move_to(win, edge.center());
        advance(win, 130);
        let panel = win.debug_bounds("right-file-tabs").unwrap();
        assert_eq!(panel.right(), edge.right());
        assert_eq!(
            win.debug_bounds("right-tabs-resize").unwrap().size.height,
            panel.size.height
        );
        panel
    };
    let hidden = |win: &mut VisualTestContext| {
        advance(win, 300);
        win.update(|_, cx| assert!(view.read(cx).right_tabs.idle_hidden()));
    };
    let panel = reveal(win);
    click(win, "open-file-list");
    let item = win.debug_bounds("file-list-item-0").unwrap();
    let outside = point(item.left() + px(5.), item.center().y);
    assert!(!panel.contains(&outside));
    move_to(win, outside);
    advance(win, 480);
    win.simulate_click(outside, Modifiers::default());
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    move_to(win, pane.center());
    hidden(win);
    reveal(win);
    tab_menu(win, "tab-container-1");
    move_to(win, pane.center());
    advance(win, 400);
    win.simulate_keystrokes("escape");
    hidden(win);
    reveal(win);
    let from = win.debug_bounds("tab-container-0").unwrap().center();
    let to = win.debug_bounds("tab-container-1").unwrap().center();
    win.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for pos in [to, pane.center(), to] {
        win.simulate_mouse_move(pos, Some(MouseButton::Left), Modifiers::default());
        advance(win, 350);
        win.update(|_, cx| assert!(view.read(cx).tab_move.is_some()));
    }
    win.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.tabs.paths()[1], Path::new("a.go"));
        assert_eq!(s.selected.as_deref(), Some(Path::new("a.go")));
    });
    move_to(win, pane.center());
    hidden(win);
    // Once the width hits its limit the pointer can leave the panel even
    // though the divider is still captured. Releasing there must dismiss it.
    reveal(win);
    resize_tabs(win, 420., false);
    assert_eq!(
        win.debug_bounds("right-file-tabs").unwrap().size.width,
        px(520.)
    );
    hidden(win);
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), before);
}

#[gpui::test]
fn menu_pins_and_closes_below_then_reopens_and_creates_from_blank(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = open_pair(&view, win);
    let status = || git(repo.path(), &["status", "--porcelain"]);
    let before = status();
    tab_menu(win, "tab-container-1");
    win.simulate_keystrokes("down enter");
    win.run_until_parked();
    win.update(|_, cx| {
        let tabs = &view.read(cx).reading.tabs;
        assert!(tabs.is_pinned(Path::new("b.go")) && !tabs.is_preview(Path::new("b.go")));
        assert_eq!(tabs.paths()[0], Path::new("b.go"));
    });
    tab_menu(win, "tab-container-0");
    click(win, "tab-close-right");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.tabs.paths(), [Path::new("b.go")]);
        assert!(s.content.contains("func makeReport"));
    });
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    tab_menu(win, "tab-container-1");
    click(win, "tab-close");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    assert_eq!(status(), before);
    let empty = win.debug_bounds("tabs-empty").unwrap();
    assert!(empty.top() >= win.debug_bounds("tab-container-0").unwrap().bottom());
    assert!(empty.size.height > px(80.));
    click(win, "tabs-empty");
    assert!(!repo.path().join("未命名.md").exists());
    click_twice(win, "tabs-empty");
    poll_until(&view, win, |s| {
        s.content_loaded && s.selected.as_deref() == Some(Path::new("未命名.md"))
    });
    win.simulate_input("draft");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tools.modified);
        assert_eq!(s.reader.read(cx).value().as_str(), "draft");
    });
    let dirty = win.debug_bounds("dirty-tab-1").unwrap();
    let close = win.debug_bounds("close-tab-1").unwrap();
    assert!(dirty.right() <= close.left() && close.right() <= empty.right());
}

#[gpui::test]
fn vertical_drag_previews_the_slot_and_esc_cancels_without_changing_the_file(
    cx: &mut TestAppContext,
) {
    let (view, win) = workspace(cx);
    let repo = open_pair(&view, win);
    let status = || git(repo.path(), &["status", "--porcelain"]);
    let before = status();
    let first = win.debug_bounds("tab-container-0").unwrap();
    let second = win.debug_bounds("tab-container-1").unwrap();
    let drag = |win: &mut VisualTestContext, reverse: bool, cancel: bool| {
        let (from, to) = if reverse {
            (first, second)
        } else {
            (second, first)
        };
        win.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::default());
        win.simulate_mouse_move(to.center(), Some(MouseButton::Left), Modifiers::default());
        win.run_until_parked();
        let slot = win.debug_bounds("file-drop-slot").unwrap();
        assert!(
            (slot.top() - to.top()).abs() < px(2.),
            "{from:?} → {to:?}, {slot:?}"
        );
        assert!((slot.size.width - to.size.width).abs() < px(2.));
        if cancel {
            win.simulate_keystrokes("escape");
        }
        win.simulate_mouse_up(to.center(), MouseButton::Left, Modifiers::default());
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(!cx.has_active_drag() && s.tab_move.is_none());
            assert_eq!(s.selected.as_deref(), Some(Path::new("b.go")));
            assert!(s.content.contains("func makeReport"));
            let index = usize::from(reverse || cancel);
            assert_eq!(s.reading.tabs.paths()[index], Path::new("b.go"));
        });
    };
    drag(win, false, true);
    drag(win, false, false);
    drag(win, true, false);
    assert_eq!(status(), before);
}

#[gpui::test]
fn right_tabs_auto_hide_leaves_scrollbar_and_draft_accessible(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!("package main\n{}", "// test\n".repeat(200));
    fs::write(repo.path().join("a.go"), &text).unwrap();
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.right_tabs = true;
            s.settings.right_tabs_auto_hide = true;
            s.settings.reduced_motion = true;
            s.settings.hide_minimap = true;
            s.settings.new_file_double = true;
        })
    });
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded && s.content == text);
    click(win, "source-lock");
    win.simulate_input("draft ");
    poll_until(&view, win, |s| s.tools.modified);
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let edge = win.debug_bounds("right-tabs-edge").unwrap();
    assert!(edge.left() >= pane.right());
    reader::drag_scrollbar(win, pane, false);
    advance(win, 450);
    let bottom = win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.right_tabs.idle_hidden());
        let offset = s.reader.read(cx).scroll_top();
        assert!(offset > pane.size.height);
        offset
    });
    for _ in 0..2 {
        move_to(win, edge.center());
        advance(win, 180);
        let empty = win.debug_bounds("tabs-empty").unwrap();
        assert!(empty.size.height > px(60.));
        win.simulate_click(empty.center(), Modifiers::default());
        win.simulate_event(ScrollWheelEvent {
            position: empty.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        move_to(win, pane.center());
        advance(win, 300);
        win.update(|_, cx| {
            let s = view.read(cx);
            let r = s.reader.read(cx);
            assert!(s.right_tabs.idle_hidden());
            assert_eq!(s.reading.bounds[0].get(), pane);
            assert_eq!(r.scroll_top(), bottom);
            assert_eq!(r.cursor(), 6);
            assert_eq!(r.value().as_str(), format!("draft {text}"));
        });
    }
    assert_eq!(fs::read_to_string(repo.path().join("a.go")).unwrap(), text);
}

#[gpui::test]
fn overflowing_list_scrolls_in_both_directions_and_reveals_the_active_file(
    cx: &mut TestAppContext,
) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    win.simulate_resize(size(px(1080.), px(560.)));
    let files: Vec<_> = (0..20)
        .map(|i| {
            let path = repo.path().join(format!(
                "module-{i}/long-configuration-provider-for-tests.go"
            ));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("// file {i}")).unwrap();
            path
        })
        .collect();
    let status = || git(repo.path(), &["status", "--porcelain"]);
    let before = status();
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.right_tabs = true;
            s.settings.wrap_tabs = true;
            s.settings.full_tab_names = true;
            s.open_paths(&files, w, cx);
        })
    });
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == "// file 19"
    });
    let panel = win.debug_bounds("right-file-tabs").unwrap();
    let area = win.debug_bounds("file-tabs").unwrap();
    let list = win.debug_bounds("open-file-list").unwrap();
    let pane = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    let viewport = win.update(|w, _| w.viewport_size());
    assert!(
        area.right() <= viewport.width && area.bottom() <= viewport.height,
        "list {list:?}, area {area:?}, pane {pane:?}, viewport {viewport:?}"
    );
    assert!(pane.right() <= panel.left() && list.bottom() <= area.top());
    assert!(area.left() >= panel.left() && area.right() <= panel.right());
    assert!(area.size.height > area.size.width);
    let title = win
        .debug_bounds("tab-title-19-module-19/long-configuration-provider-for-tests.go")
        .unwrap();
    assert!(
        title.size.width > px(40.)
            && title.right() <= win.debug_bounds("close-tab-19").unwrap().left()
    );
    let visible = |win: &mut VisualTestContext, tab: &'static str, close: &'static str| {
        let row = win.debug_bounds(tab).unwrap();
        let button = win.debug_bounds(close).unwrap();
        assert!(
            row.top() >= area.top() && row.bottom() <= area.bottom(),
            "{row:?} in {area:?}"
        );
        assert!(button.right() <= area.right() && row.contains(&button.center()));
        assert_eq!(win.debug_bounds("open-file-list").unwrap(), list);
        assert_eq!(
            win.update(|_, cx| view.read(cx).reading.bounds[0].get()),
            pane
        );
    };
    visible(win, "tab-container-19", "close-tab-19");
    let wheel = |win: &mut VisualTestContext, dy| {
        win.simulate_event(ScrollWheelEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        win.update(|_, cx| view.read(cx).file_tabs_scroll.offset())
    };
    assert_eq!(wheel(win, 2000.), point(px(0.), px(0.)));
    visible(win, "tab-container-0", "close-tab-0");
    // Resizing must not scroll back to the active file or repeat the path comparisons.
    super::super::tabs::TITLE_LOOKUPS.set(0);
    resize_tabs(win, 50., false);
    assert_eq!(
        win.update(|_, cx| view.read(cx).file_tabs_scroll.offset().y),
        px(0.)
    );
    resize_tabs(win, -50., false);
    visible(win, "tab-container-0", "close-tab-0");
    assert_eq!(super::super::tabs::TITLE_LOOKUPS.get(), 0);
    assert!(wheel(win, -2000.).y < px(-100.));
    visible(win, "tab-container-19", "close-tab-19");
    click(win, "open-file-list");
    let item = win.debug_bounds("file-list-item-0").unwrap();
    assert!(
        item.left() >= px(0.) && item.right() <= viewport.width,
        "item {item:?}"
    );
    click(win, "file-list-item-0");
    poll_until(&view, win, |s| s.content_loaded && s.content == "// file 0");
    visible(win, "tab-container-0", "close-tab-0");
    wheel(win, -2000.);
    click(win, "tab-container-19");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == "// file 19"
    });
    click(win, "close-tab-19");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == "// file 18"
    });
    visible(win, "tab-container-18", "close-tab-18");
    // Dragging up from the last visible slot should scroll the list, not the
    // editor. Releasing over the editor cancels the reorder.
    let from = win.debug_bounds("tab-container-18").unwrap().center();
    let edge = point(from.x, area.top() + px(5.));
    let before_drag = win.update(|_, cx| view.read(cx).file_tabs_scroll.offset());
    win.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for _ in 0..4 {
        win.simulate_mouse_move(edge, Some(MouseButton::Left), Modifiers::default());
        win.run_until_parked();
    }
    let during_drag = win.update(|_, cx| view.read(cx).file_tabs_scroll.offset());
    assert!(during_drag.y > before_drag.y && during_drag.x == px(0.));
    win.simulate_mouse_move(pane.center(), Some(MouseButton::Left), Modifiers::default());
    win.simulate_mouse_up(pane.center(), MouseButton::Left, Modifiers::default());
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.tab_move.is_none() && !cx.has_active_drag());
        assert_eq!(s.reading.tabs.paths().last(), s.selected.as_ref());
        assert_eq!(s.content, "// file 18");
    });
    // A manual scroll away from the active file survives both left-pane changes.
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    assert_eq!(wheel(win, 2000.).y, px(0.));
    for _ in 0..2 {
        click(win, "sidebar-toggle");
        win.run_until_parked();
        assert_eq!(win.debug_bounds("file-tabs").unwrap(), area);
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.file_tabs_scroll.offset().y, px(0.));
            assert_eq!(s.content, "// file 18");
        });
    }
    assert_eq!(status(), before);
}
