use super::{compare::git, symbol_hover::hit, *};
use gpui::{Bounds, Pixels, VisualTestContext};
use std::{fs, path::Path, sync::atomic::Ordering, time::Duration};

fn open_java<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    tools: &Path,
) -> (gpui::Entity<Workspace>, &'a mut VisualTestContext) {
    // The server ignores cancellation. Only the test releases each reply, even
    // when the next request is already in flight or the source tab has closed.
    let script = tools.join("server.py");
    fs::write(
        &script,
        r#"import json, pathlib, sys, time
gates = pathlib.Path(__file__).parent
n = len(list(gates.glob('query*')))
types = {f'jdt://contents/java.base/java.util/Group.java?=lib%28FastMap{i:02}.class':
         f'FastMap{i:02}' for i in range(16)}
while line := sys.stdin.buffer.readline():
    size = int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg = json.loads(sys.stdin.buffer.read(size))
    if 'id' not in msg: continue
    reply = dict(jsonrpc='2.0', id=msg['id'])
    if msg['method'] == 'initialize':
        reply['result'] = {'capabilities': {}}
    elif (gates/'hierarchy').exists() and msg['method'] == 'textDocument/implementation':
        (gates/'requested').touch()
        while not (gates/'list-ready').exists(): time.sleep(.005)
        reply['result'] = [dict(uri=url, range={'start': {'line': 0, 'character': 0}})
                           for url in types]
    else:
        n += 1
        name = types[msg['params']['uri']] if msg['method'] == 'java/classFileContents' else None
        (gates/f'query{n}').write_text(name or msg['method'])
        while not (gates/f'reply{n}').exists(): time.sleep(.005)
        if name:
            reply['result'] = f'// {name}\npackage java.util;\nclass {name} implements Map {{}}\n'
        elif msg['method'] == 'textDocument/implementation':
            url = pathlib.Path('StockMap.java').absolute().as_uri()
            reply['result'] = [dict(uri=url, range={'start': {'line': 0, 'character': 6}})]
        else:
            reply['error'] = dict(code=-32603, message='analysis failed')
    data = json.dumps(reply).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#,
    )
    .unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("java".into(), format!("python3 '{}'", script.display()));
            s.open(root.to_owned(), cx);
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    (view, cx)
}

fn click_symbol(
    view: &gpui::Entity<Workspace>,
    cx: &mut VisualTestContext,
    needle: &str,
    alt: bool,
) {
    let p = hit(view, cx, needle);
    cx.simulate_click(
        p,
        Modifiers {
            alt,
            platform: true,
            ..Default::default()
        },
    );
}

fn wait_for_query(
    view: &gpui::Entity<Workspace>,
    cx: &mut VisualTestContext,
    tools: &Path,
    n: u8,
    expected: &str,
) {
    let receipt = tools.join(format!("query{n}"));
    poll_until(view, cx, |_| receipt.metadata().is_ok_and(|m| m.len() > 0));
    assert_eq!(fs::read_to_string(receipt).unwrap(), expected);
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).reading.progress.is_some()));
    progress_card(cx);
}

fn progress_card(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let panel = cx
        .debug_bounds("navigation-progress")
        .expect("missing progress");
    let card = cx
        .debug_bounds("symbol-candidate-card")
        .expect("loading must be inside the candidate picker");
    let label = cx.debug_bounds("navigation-progress-label").unwrap();
    let button = cx.debug_bounds("dismiss-candidates").unwrap();
    let size = cx.update(|w, _| w.viewport_size());
    assert!(card.contains(&panel.center()) && card.contains(&label.center()));
    assert!(card.top() >= px(0.) && card.bottom() <= size.height);
    assert!(card.left() >= px(0.) && card.right() <= size.width);
    assert!(label.size.width > px(48.));
    assert!(button.size.width > px(12.) && card.contains(&button.center()));
    assert!(button.right() > card.right() - px(32.) && button.top() < card.top() + px(24.));
    card
}

#[gpui::test]
fn java_progress_can_cancel_and_retry_in_reader_and_preview(cx: &mut TestAppContext) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    let caller = "import java.util.Map;\nclass Orders {\n    Map<String, Integer> stock;\n    Missing unknown;\n}\n".to_owned()
        + &"// padding\n".repeat(80);
    let body = "class StockMap implements java.util.Map<String, Integer> {}\n";
    fs::write(root.join("Orders.java"), &caller).unwrap();
    fs::write(root.join("StockMap.java"), body).unwrap();
    let status = || git(&root, &["status", "--porcelain"]);
    let before = status();
    let tools = tempfile::tempdir().unwrap();
    let (view, cx) = open_java(cx, &root, tools.path());
    let open = |cx: &mut VisualTestContext| {
        click(cx, "file-0");
        poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    };
    open(cx);
    let waiting = |cx: &mut VisualTestContext, n: u8, method: &str| {
        wait_for_query(
            &view,
            cx,
            tools.path(),
            n,
            &format!("textDocument/{method}"),
        );
        cx.update(|_, cx| view.read(cx).reading.cancel.clone())
    };
    let reply = |n: u8| fs::write(tools.path().join(format!("reply{n}")), "").unwrap();
    let hidden = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        // GPUI can retain selector bounds after an element has disappeared.
        cx.update(|_, cx| {
            let reading = &view.read(cx).reading;
            assert!(reading.progress.is_none() && reading.candidates.is_none());
        });
    };
    let origin = hit(&view, cx, "Map<");
    click_symbol(&view, cx, "Map<", true);
    let first = waiting(cx, 1, "implementation");
    let loading = progress_card(cx);
    assert!(loading.top() > origin.y && loading.top() < origin.y + px(36.));
    assert!(loading.left() <= origin.x && loading.right() > origin.x);
    assert!(cx.debug_bounds("navigation-progress-elapsed").is_none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let elapsed = cx.debug_bounds("navigation-progress-elapsed").unwrap();
    let label = cx.debug_bounds("navigation-progress-label").unwrap();
    let card = cx.debug_bounds("symbol-candidate-card").unwrap();
    assert_eq!(card, loading);
    assert!(card.contains(&elapsed.center()) && !label.intersects(&elapsed));
    let cursor = cx.update(|_, cx| view.read(cx).reader.read(cx).cursor());
    cx.simulate_keystrokes("escape");
    hidden(cx);
    assert!(first.load(Ordering::Relaxed));
    wait_for_cancel(&view, cx);
    cx.simulate_keystrokes("alt-cmd-b");
    reply(1);
    cx.simulate_resize(size(px(680.), px(540.)));
    let second = waiting(cx, 2, "implementation");
    click(cx, "dismiss-candidates");
    hidden(cx);
    assert!(second.load(Ordering::Relaxed));
    cx.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(s.content, caller);
        assert_eq!(s.reader.read(cx).cursor(), cursor);
        assert!(s.reader.read(cx).focus_handle(cx).is_focused(w));
        assert!(!s.status.contains("正在分析"));
    });
    cx.simulate_resize(size(px(1400.), px(900.)));
    reply(2);
    click_symbol(&view, cx, "Map<", true);
    let third = waiting(cx, 3, "implementation");
    let panel = progress_card(cx);
    let center = panel.center();
    // The picker owns clicks and scrolling over its content. Neither should
    // dismiss a loading row or change the reading location behind it.
    cx.simulate_click(center, Modifiers::default());
    let line_y = cx.update(|_, cx| view.read(cx).viewport.row_y(false, 1));
    for delta in [-280., 280.] {
        cx.simulate_event(ScrollWheelEvent {
            position: center,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.viewport.row_y(false, 1), line_y);
            assert!(s.reading.progress.is_some());
        });
        assert_eq!(progress_card(cx), panel);
    }
    let blank = hit(&view, cx, "Map<") + point(px(450.), px(0.));
    assert!(!panel.contains(&blank));
    cx.simulate_click(blank, Modifiers::default());
    hidden(cx);
    assert!(third.load(Ordering::Relaxed));
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), cursor));
    wait_for_cancel(&view, cx);
    reply(3);

    click_symbol(&view, cx, "Map<", true);
    waiting(cx, 4, "implementation");
    cx.simulate_keystrokes("cmd-w");
    hidden(cx);
    reply(4);
    open(cx);

    click(cx, "search-project");
    cx.simulate_input("Orders.java");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    click_symbol(&view, cx, "Map<", true);
    let preview = waiting(cx, 5, "implementation");
    let outside = point(px(20.), px(100.));
    assert!(!progress_card(cx).contains(&outside));
    cx.simulate_click(outside, Modifiers::default());
    hidden(cx);
    assert!(preview.load(Ordering::Relaxed));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::Search && s.preview.read(cx).value().as_ref() == caller);
    });
    wait_for_cancel(&view, cx);
    reply(5);
    click_symbol(&view, cx, "Map<", true);
    let preview = waiting(cx, 6, "implementation");
    cx.simulate_keystrokes("escape");
    hidden(cx);
    assert!(preview.load(Ordering::Relaxed));
    cx.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Search));
    wait_for_cancel(&view, cx);
    reply(6);
    click_symbol(&view, cx, "Missing", false);
    waiting(cx, 7, "definition");
    reply(7);
    poll_until(&view, cx, |s| s.reading.notice.is_some());
    hidden(cx);
    assert!(cx.debug_bounds("navigation-miss").is_some());
    cx.simulate_keystrokes("escape escape");

    click_symbol(&view, cx, "Map<", true);
    waiting(cx, 8, "implementation");
    reply(8);
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == body && s.reading.pending.is_none()
    });
    hidden(cx);
    cx.update(|_, cx| {
        let s = view.read(cx);
        let source = &s.reading.sources[s.selected.as_ref().unwrap()];
        assert_eq!(source.project_root(), root);
        assert_eq!(source.git_path(), Some(Path::new("StockMap.java")));
        assert_eq!(s.reader.read(cx).cursor(), body.find("StockMap").unwrap());
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    hidden(cx);
    assert_eq!(status(), before);
}

fn wait_for_cancel(view: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) {
    use alula_code::navigation::lsp::Phase;
    poll_until(view, cx, |s| {
        let phase = s.server.as_ref().unwrap().report().phase;
        assert_ne!(
            phase,
            Phase::Failed,
            "user cancellation is not a server failure"
        );
        phase == Phase::Ready
    });
}

#[gpui::test]
fn java_progress_fetches_only_the_chosen_implementation(cx: &mut TestAppContext) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    let caller = "import java.util.Map;\n".to_owned()
        + &"// padding\n".repeat(22)
        + "class Orders { Map<String, Integer> stock; }\n";
    fs::write(root.join("Orders.java"), &caller).unwrap();
    let status = || git(&root, &["status", "--porcelain"]);
    let before = status();
    let tools = tempfile::tempdir().unwrap();
    fs::write(tools.path().join("hierarchy"), "").unwrap();
    let (view, cx) = open_java(cx, &root, tools.path());
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);

    cx.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    // There is room below for a loading row but not the full result list.
    // Both must open above the source line so the picker doesn't flip sides.
    let anchor = hit(&view, cx, "Map<");
    cx.simulate_resize(size(px(1400.), anchor.y + px(230.)));
    cx.run_until_parked();
    // 16 implementors sharing a source filename exceed the eager fetch limit.
    // No classFileContents request can finish until explicitly released below.
    let show = |cx: &mut VisualTestContext| {
        click_symbol(&view, cx, "Map<", true);
        let ready = tools.path().join("list-ready");
        let loading = (!ready.exists()).then(|| {
            poll_until(&view, cx, |_| tools.path().join("requested").exists());
            cx.executor().advance_clock(Duration::from_millis(250));
            cx.run_until_parked();
            let card = progress_card(cx);
            cx.update(|_, cx| {
                let progress = view.read(cx).reading.progress.as_ref().unwrap();
                assert_eq!(progress.title, "Map 的实现");
                assert!(progress.label.contains("实现"));
            });
            fs::write(&ready, "").unwrap();
            card
        });
        poll_until(&view, cx, |s| {
            assert!(s.reading.notice.is_none());
            s.reading.candidates.is_some()
        });
        cx.update(|_, cx| {
            let state = &view.read(cx).reading;
            assert!(state.progress.is_none());
            let result = state.candidates.as_ref().unwrap();
            assert_eq!(result.deferred.len(), 16);
            assert!(!result.truncated);
        });
        let card = cx.debug_bounds("symbol-candidate-card").unwrap();
        if let Some(loading) = loading {
            assert!(loading.bottom() < anchor.y && loading.bottom() > anchor.y - px(36.));
            assert_eq!(loading.bottom(), card.bottom());
            assert_eq!(loading.left(), card.left());
            assert_eq!(loading.size.width, card.size.width);
            assert!(loading.size.height < card.size.height);
        }
        let first = cx.debug_bounds("candidate-deferred-0").unwrap();
        assert!(first.size.width > px(20.) && card.contains(&first.center()));
        click(cx, "candidate-filter");
        card
    };
    let fetching = |cx: &mut VisualTestContext, n: u8, name: &str, card: Bounds<Pixels>| {
        // Selecting a row reuses the already visible picker immediately.
        cx.run_until_parked();
        cx.update(|_, cx| {
            let progress = view.read(cx).reading.progress.as_ref().unwrap();
            assert_eq!(progress.seconds, Some(0));
            assert_eq!(progress.title, "Map 的实现");
            assert!(progress.label.contains(name));
        });
        assert_eq!(progress_card(cx), card);
        wait_for_query(&view, cx, tools.path(), n, name);
        assert_eq!(progress_card(cx), card);
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.content, caller);
            s.reading.cancel.clone()
        })
    };
    for (n, row, id) in [
        (1, 13, "candidate-file-13"),
        (2, 14, "candidate-file-14"),
        (3, 15, "candidate-file-15"),
    ] {
        let card = show(cx);
        assert!(!tools.path().join(format!("query{n}")).exists());
        cx.simulate_input(&format!("fastmap{row}"));
        poll_until(&view, cx, |s| s.reading.candidate_rows == [row]);
        click(cx, id);
        let token = fetching(cx, n, &format!("FastMap{row}"), card);
        let origin = cx.update(|_, cx| view.read(cx).reader.read(cx).cursor());
        match n {
            1 => {
                let outside = hit(&view, cx, "Map<") + point(px(120.), px(0.));
                assert!(!card.contains(&outside));
                cx.simulate_click(outside, Modifiers::default());
            }
            2 => click(cx, "dismiss-candidates"),
            _ => cx.simulate_keystrokes("escape"),
        }
        cx.run_until_parked();
        assert!(token.load(Ordering::Relaxed));
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.reading.candidates.is_none() && s.reading.progress.is_none());
            assert_eq!(s.reader.read(cx).cursor(), origin);
        });
        wait_for_cancel(&view, cx);
        fs::write(tools.path().join(format!("reply{n}")), "").unwrap();
    }

    let card = show(cx);
    cx.simulate_input("FastMap1");
    poll_until(&view, cx, |s| s.reading.candidate_rows.len() == 6);
    cx.simulate_keystrokes("down enter");
    fetching(cx, 4, "FastMap11", card);
    fs::write(tools.path().join("reply4"), "").unwrap();
    let body = "// FastMap11\npackage java.util;\nclass FastMap11 implements Map {}\n";
    let landed = |cx: &mut VisualTestContext| {
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content == body && s.reading.pending.is_none()
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            let id = &s.reading.sources[s.selected.as_ref().unwrap()];
            assert_eq!(id.project_root(), root);
            assert!(id.git_path().is_none() && id.path().ends_with("Group.java"));
            assert!(!s.can_edit_source() && s.reading.progress.is_none());
            assert_eq!(s.reader.read(cx).cursor(), body.rfind("FastMap11").unwrap());
            id.clone()
        })
    };
    let target = landed(cx);
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    cx.simulate_keystrokes("alt-cmd-right");
    assert_eq!(target, landed(cx));
    assert!(!tools.path().join("query5").exists());
    assert_eq!(status(), before);
}
