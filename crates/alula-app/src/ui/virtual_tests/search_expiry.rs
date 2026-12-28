use super::super::Response;
use super::*;
use std::time::Duration;

fn advance(win: &mut gpui::VisualTestContext, seconds: u64) {
    win.run_until_parked();
    win.executor().advance_clock(Duration::from_secs(seconds));
    win.run_until_parked();
}

// Reopening starts both a preview and a refresh. Control their delivery
// order so fast disks exercise the same races as large projects.
fn reopen_pending(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
) -> (Response, Response) {
    let (tx, rx) = std::sync::mpsc::channel();
    let sender = win.update(|_, cx| view.update(cx, |s, _| std::mem::replace(&mut s.sender, tx)));
    win.simulate_keystrokes("shift-cmd-f");
    win.update(|_, cx| view.update(cx, |s, _| s.sender = sender));
    match (rx.recv(), rx.recv()) {
        (Ok(p @ Response::Preview(..)), Ok(r @ Response::Search(..)))
        | (Ok(r @ Response::Search(..)), Ok(p @ Response::Preview(..))) => (p, r),
        _ => panic!("expected one preview and one search"),
    }
}

fn deliver(view: &gpui::Entity<Workspace>, win: &mut gpui::VisualTestContext, reply: Response) {
    win.update(|_, cx| {
        let s = view.read(cx);
        s.sender.send(reply).unwrap();
        let _ = s.diff_ready.try_send(());
    });
    win.run_until_parked();
}

#[gpui::test]
fn reopened_results_refresh_other_files_without_replacing_the_preview(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("makeReport");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.simulate_keystrokes("down");
    poll_until(&view, win, |s| {
        s.reading.hit == 1 && s.reading.preview.is_some()
    });
    let hits = win.update(|_, cx| view.read(cx).search_hits.clone());
    advance(win, 301);
    win.simulate_keystrokes("escape");
    advance(win, 299);
    std::fs::write(
        repo.path().join("a.go"),
        "package demo\n// makeReport makeReport\n",
    )
    .unwrap();
    let (preview, refresh) = reopen_pending(&view, win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(Arc::ptr_eq(&s.search_hits, &hits));
        assert!(s.lookup.reused && !s.lookup.loading && s.reading.hit == 1);
    });
    deliver(&view, win, preview);
    let seq = win.update(|_, cx| view.read(cx).reading.preview_generation);
    deliver(&view, win, refresh);
    win.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits.len(), 3);
        assert_eq!(s.reading.hit, 2);
        assert_eq!(s.search_hits[2], hits[1]);
        assert_eq!(s.reading.preview_generation, seq);
        assert!(s.query.read(cx).focus_handle(cx).is_focused(w));
    });
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    win.update(|_, cx| assert!(view.read(cx).content.contains("return n,nil")));
}

#[gpui::test]
fn refresh_obeys_current_selection_and_manual_clear(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("makeReport");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.simulate_keystrokes("escape");
    advance(win, 30);
    let (preview, refresh) = reopen_pending(&view, win);
    win.simulate_keystrokes("down");
    poll_until(&view, win, |s| {
        s.reading.hit == 1 && s.reading.preview.is_some()
    });
    deliver(&view, win, preview);
    deliver(&view, win, refresh);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.hit, 1);
        assert!(s.preview.read(cx).value().contains("return n,nil"));
    });
    win.simulate_keystrokes("escape");
    advance(win, 30);
    let (preview, refresh) = reopen_pending(&view, win);
    win.simulate_keystrokes("cmd-a backspace");
    deliver(&view, win, refresh);
    deliver(&view, win, preview);
    advance(win, 1);
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(
            s.query.read(cx).value().is_empty() && s.query.read(cx).focus_handle(cx).is_focused(w)
        );
        assert!(
            s.recent_search.is_none() && s.search_hits.is_empty() && s.reading.preview.is_none()
        );
    });
}

#[gpui::test]
fn stale_return_does_not_open_a_different_refreshed_result(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("makeReport");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.simulate_keystrokes("escape");
    advance(win, 30);
    std::fs::write(repo.path().join("a.go"), "package demo\n// gone\n").unwrap();
    let (preview, refresh) = reopen_pending(&view, win);
    win.simulate_keystrokes("enter");
    deliver(&view, win, refresh);
    deliver(&view, win, preview);
    poll_until(&view, win, |s| {
        s.search_hits.len() == 1 && s.reading.preview.is_some()
    });
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Search && s.selected.is_none());
        assert!(s.search_hits[0].path.ends_with("b.go"));
    });
}

#[gpui::test]
fn changing_projects_drops_file_matches_and_rebuilds_on_find(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _first = test_repo(&view, win);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("cmd-f");
    win.simulate_input("makeReport");
    win.run_until_parked();
    win.update(|_, cx| assert!(view.read(cx).matches.current_offset().is_some()));
    let _second = test_repo(&view, win);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.file_find_visible && s.matches.current_offset().is_none());
        assert_eq!(s.file_find.read(cx).value(), "makeReport");
    });
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded);
    win.simulate_keystrokes("cmd-f");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.file_find_visible);
        assert_eq!(s.matches.current_offset(), s.content.find("makeReport"));
    });
}

#[gpui::test]
fn closing_large_preview_releases_editor_but_reuses_results(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!(
        "package demo\nfunc uniquePreview() {{}}\n{}",
        "// filler\n".repeat(10_000)
    );
    std::fs::write(repo.path().join("a.go"), &text).unwrap();
    let status = || compare::git(repo.path(), &["status", "--porcelain"]);
    let original = status();
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("uniquePreview");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    let (preview, hits) = win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.preview.read(cx).text().len(), text.len());
        (s.preview.entity_id(), Arc::downgrade(&s.search_hits))
    });
    win.simulate_keystrokes("escape");
    advance(win, 1);
    poll_until(&view, win, |s| s.overlay == Overlay::None);
    // GPUI may retain the last painted frame. The workspace must no longer
    // hold that editor or its line and token buffers.
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_ne!(s.preview.entity_id(), preview);
        assert_eq!(s.preview.read(cx).text().len(), 0);
    });
    win.simulate_keystrokes("shift-cmd-f");
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(Arc::ptr_eq(&s.search_hits, &hits.upgrade().unwrap()));
        assert!(s.query.read(cx).focus_handle(cx).is_focused(w));
    });
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.update(|_, cx| assert_eq!(view.read(cx).preview.read(cx).text().len(), text.len()));
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    win.update(|_, cx| assert_eq!(view.read(cx).content, text));
    assert_eq!(status(), original);
}

#[gpui::test]
fn disabled_query_expiry_still_bounds_each_parked_result_page(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _first = test_repo(&view, win);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.search_clear_minutes = 0));
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("makeReport");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.simulate_keystrokes("down");
    poll_until(&view, win, |s| {
        s.reading.hit == 1 && s.reading.preview.is_some()
    });
    let first = win.update(|_, cx| view.read(cx).search_hits.clone());
    win.simulate_keystrokes("escape");
    let _second = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("makeReport");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    let second = win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!Arc::ptr_eq(&s.search_hits, &first));
        assert_eq!(s.reading.hit, 0);
        Arc::downgrade(&s.search_hits)
    });
    win.simulate_keystrokes("escape");
    click(win, "project-label-0");
    win.simulate_keystrokes("shift-cmd-f");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(Arc::ptr_eq(&s.search_hits, &first));
        assert_eq!(s.reading.hit, 1);
    });
    advance(win, 299);
    assert!(second.upgrade().is_some());
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    assert!(second.upgrade().is_none());
    win.update(|_, cx| assert!(Arc::ptr_eq(&view.read(cx).search_hits, &first)));
    win.simulate_keystrokes("escape");
    advance(win, 301);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.query.read(cx).value(), "makeReport");
        assert!(s.recent_search.is_none());
    });
    win.simulate_keystrokes("shift-cmd-f");
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.update(|_, cx| assert!(!Arc::ptr_eq(&view.read(cx).search_hits, &first)));
}

#[gpui::test]
fn search_preview_remembers_clicked_and_keyboard_positions(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = format!(
        "package demo\n// 你好 firstClick\n{}// 🧭 secondClick\n{}",
        "// line\n".repeat(32),
        "// line\n".repeat(60)
    );
    std::fs::write(repo.path().join("a.go"), &text).unwrap();
    compare::git(repo.path(), &["add", "."]);
    let status = || compare::git(repo.path(), &["status", "--porcelain"]);
    let original_status = status();
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("return n,nil")
    });
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input(".go");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    let cursor = |win: &mut gpui::VisualTestContext| {
        win.update(|_, cx| view.read(cx).preview.read(cx).cursor())
    };
    let select = |win: &mut gpui::VisualTestContext, name: &str| {
        let point = symbol_hover::hit(&view, win, name);
        win.simulate_click(point, Modifiers::default());
        win.run_until_parked();
        let offset = cursor(win);
        let start = text.find(name).unwrap();
        assert!(
            (start..start + name.len()).contains(&offset),
            "{name}: {offset}, expected around {start}"
        );
        offset
    };
    let layout = |win: &mut gpui::VisualTestContext| {
        (
            win.debug_bounds("project-query").unwrap(),
            win.debug_bounds("exit-search").unwrap(),
            win.update(|_, cx| view.read(cx).reading.bounds[1].get()),
        )
    };
    let before = layout(win);
    assert!(win.debug_bounds("preview-back").is_none());
    let first = select(win, "firstClick");
    assert_eq!(layout(win), before);
    let back = win.debug_bounds("preview-back").unwrap();
    let forward = win.debug_bounds("preview-forward").unwrap();
    assert!(back.right() <= forward.left() && forward.bottom() <= before.2.top());
    let scroll_at = symbol_hover::hit(&view, win, "firstClick");
    win.simulate_event(ScrollWheelEvent {
        position: scroll_at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-600.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    assert_eq!(cursor(win), first);
    let second = select(win, "secondClick");
    win.simulate_keystrokes("right right right");
    assert_eq!(cursor(win), second + 3);
    let check = |win: &mut gpui::VisualTestContext, expected: usize| {
        poll_until(&view, win, |s| s.lookup.pending_preview.is_none());
        win.run_until_parked();
        assert_eq!(cursor(win), expected);
        win.update(|_, cx| {
            let s = view.read(cx);
            let t = s.reading.preview.as_ref().unwrap();
            assert_eq!(t.source.git_path().unwrap().to_str(), Some("a.go"));
            assert!(t.verify(&text));
            assert_eq!(t.position.offset(&text), Some(expected));
            let y = px(s.viewport.row_y(true, t.position.row));
            assert!(y >= px(0.) && y < s.reading.bounds[1].get().size.height);
            assert!(
                s.session.destination(true).is_none() && s.session.destination(false).is_none()
            );
            assert!(s.content.contains("return n,nil"));
        });
    };
    click(win, "preview-back");
    check(win, second);
    win.simulate_keystrokes("alt-cmd-left");
    check(win, first);
    win.simulate_keystrokes("alt-cmd-left");
    check(win, 0);
    click(win, "preview-forward");
    check(win, first);
    win.simulate_keystrokes("alt-cmd-right");
    check(win, second);
    win.simulate_keystrokes("alt-cmd-right");
    check(win, second + 3);
    win.simulate_keystrokes("left enter");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::None && s.content_loaded && s.content == text
    });
    win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), second + 2));
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("return n,nil")
    });
    click(win, "search-project");
    poll_until(&view, win, |s| s.reading.preview.is_some());
    let generation = win.update(|_, cx| view.read(cx).reading.preview_generation);
    win.simulate_keystrokes("alt-cmd-left alt-cmd-right");
    win.update(|_, cx| assert_eq!(view.read(cx).reading.preview_generation, generation));
    assert_eq!(cursor(win), 0);
    let first = select(win, "firstClick");
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.lookup.pending_preview.is_none());
    let branch = select(win, "demo");
    assert_ne!(first, branch);
    win.simulate_keystrokes("alt-cmd-right");
    poll_until(&view, win, |s| s.lookup.pending_preview.is_none());
    assert_eq!(cursor(win), branch);
    win.simulate_keystrokes("right left shift-right shift-left");
    let pos = symbol_hover::hit(&view, win, "firstClick");
    win.simulate_click(
        pos,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    win.update(|_, cx| assert!(!view.read(cx).preview.read(cx).code_selection().is_empty()));
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.lookup.pending_preview.is_none());
    assert_eq!(cursor(win), 0);
    // Up and Down still belong to the result list, even with preview focus.
    for (key, name) in [("down", "b.go"), ("up", "a.go")] {
        win.simulate_keystrokes(key);
        poll_until(&view, win, |s| {
            s.reading
                .preview
                .as_ref()
                .is_some_and(|t| t.source.path().ends_with(name))
        });
        assert_eq!(cursor(win), 0);
    }
    win.simulate_keystrokes("escape");
    assert_eq!(status(), original_status);
}

#[gpui::test]
fn search_expires_only_after_five_minutes_closed(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let _repo = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    click(win, "search-case");
    click(win, "search-regex");
    click(win, "search-word");
    click(win, "project-query");
    win.simulate_input("makeReport");
    click(win, "search-scope");
    win.simulate_input("*.go");
    advance(win, 1);
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.simulate_click(point(px(12.), px(120.)), Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::None));
    advance(win, 299);
    click(win, "search-project");
    poll_until(&view, win, |s| s.reading.preview.is_some());
    win.simulate_keystrokes("down");
    advance(win, 301);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.query.read(cx).value(), "makeReport");
        assert_eq!(s.reading.hit, 1);
    });
    win.simulate_keystrokes("enter");
    poll_until(&view, win, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    win.simulate_keystrokes("cmd-f cmd-a");
    win.simulate_input("func");
    advance(win, 299);
    win.update(|_, cx| assert_eq!(view.read(cx).query.read(cx).value(), "makeReport"));
    advance(win, 2);
    win.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(s.query.read(cx).value(), "");
        assert!(s.recent_search.is_none());
        assert!(s.content_loaded && s.selected.is_some());
        assert!(s.file_find_visible && s.file_find.read(cx).focus_handle(cx).is_focused(w));
        assert_eq!(s.file_find.read(cx).value(), "func");
    });
    win.simulate_keystrokes("escape");
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_keystrokes("cmd-z");
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Search && s.query.read(cx).focus_handle(cx).is_focused(w));
        assert_eq!(s.query.read(cx).value(), "");
        assert!(s.search_hits.is_empty() && !s.lookup.loading && s.reading.preview.is_none());
        assert_eq!(s.search_scope.read(cx).value(), "*.go");
        assert!(s.search_regex && s.settings.whole_word && !s.settings.case_sensitive);
    });
    win.simulate_input("run");
    advance(win, 1);
    poll_until(&view, win, |s| {
        s.search_hits.len() == 1 && s.reading.preview.is_some()
    });
}

#[gpui::test]
fn search_expiry_can_be_disabled_and_reconfigured(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(temp.path().join("settings.json"));
    let (view, win) = config::configured_workspace(cx, store.clone());
    let _repo = test_repo(&view, win);
    let configure = |win: &mut gpui::VisualTestContext, minutes: u32| {
        win.simulate_keystrokes("cmd-,");
        click(win, "settings-search");
        click(win, "search-clear-minutes-number");
        win.simulate_keystrokes("cmd-a");
        win.simulate_input(&minutes.to_string());
        win.simulate_keystrokes("enter");
        win.simulate_keystrokes("escape");
        assert_eq!(store.load().unwrap().search_clear_minutes, minutes);
    };
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("makeReport");
    win.simulate_keystrokes("escape");
    configure(win, 0);
    advance(win, 301);
    win.simulate_keystrokes("shift-cmd-f");
    poll_until(&view, win, |s| s.reading.preview.is_some());
    click(win, "exit-search");
    configure(win, 1);
    advance(win, 59);
    win.update(|_, cx| assert_eq!(view.read(cx).query.read(cx).value(), "makeReport"));
    advance(win, 1);
    click(win, "search-project");
    win.update(|_, cx| assert_eq!(view.read(cx).query.read(cx).value(), ""));
}

#[gpui::test]
fn search_expiry_is_independent_for_parked_projects(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let first = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("first");
    win.simulate_keystrokes("escape");
    advance(win, 200);
    let second = test_repo(&view, win);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("second");
    win.simulate_keystrokes("escape");
    advance(win, 110);
    for (tab, project, expected) in [
        ("project-label-0", &first, ""),
        ("project-label-1", &second, "second"),
    ] {
        click(win, tab);
        let root = project.path().canonicalize().unwrap();
        poll_until(&view, win, |s| s.root.as_ref() == Some(&root) && !s.busy);
        win.simulate_keystrokes("shift-cmd-f");
        win.update(|_, cx| assert_eq!(view.read(cx).query.read(cx).value(), expected));
        win.simulate_keystrokes("cmd-z");
        win.update(|_, cx| assert_eq!(view.read(cx).query.read(cx).value(), expected));
        win.simulate_keystrokes("escape");
    }
    click(win, "close-project-0");
    click(win, "close-project-0");
    poll_until(&view, win, |s| s.root.is_none());
    click(win, "search-project");
    win.simulate_keystrokes("cmd-z");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Search);
        assert_eq!(s.query.read(cx).value(), "");
    });
}
