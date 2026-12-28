use super::{compare::git, navigation_feedback::command_click_at, *};
use alula_code::navigation::{Intent, lsp::Phase};
use std::{fs, time::Duration};

#[gpui::test]
fn navigation_reuses_checked_locations_while_server_restarts(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("references.py");
    let blocked = tools.path().join("hold");
    let source = "package demo\nfunc choose() {}\n";
    let uses = "package demo\nfunc first() { choose() }\nfunc second() { choose() }\n";
    fs::write(repo.path().join("a.go"), source).unwrap();
    fs::write(repo.path().join("b.go"), uses).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy);
    let status = || git(repo.path(), &["status", "--porcelain"]);
    let before = status();
    fs::write(
        &script,
        r#"import json,sys,pathlib,time
root=pathlib.Path(__file__).parent
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in msg: continue
    if msg['method']=='initialize':
        while (root/'hold').exists(): time.sleep(.01)
        result={'capabilities':{}}
    else:
        file=pathlib.Path('b.go').absolute()
        result=[dict(uri=file.as_uri(),range={'start':{'line':i,'character':s.index('choose')}})
                for i,s in enumerate(file.read_text().splitlines()) if 'choose' in s]
        if (root/'only_first').exists(): result=result[:1]
    data=json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#,
    )
    .unwrap();
    let server = cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("go".into(), format!("python3 '{}'", script.display()));
            s.reset_server();
            s.server.clone().unwrap()
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    let at = source.find("choose").unwrap();
    command_click_at(&view, cx, at + 1);
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    cx.update(|_, cx| {
        let r = view.read(cx).reading.candidates.as_ref().unwrap();
        assert_eq!(r.intent, Intent::References);
        assert_eq!(r.targets.len(), 2);
        assert!(r.server.is_some());
    });
    cx.simulate_keystrokes("escape");
    fs::write(&blocked, "").unwrap();
    fs::write(tools.path().join("only_first"), "").unwrap();
    assert!(server.release_idle(Duration::ZERO));
    let start = std::time::Instant::now();
    command_click_at(&view, cx, at + 3);
    // The server cannot answer. No UI polling or simulated time advancement
    // should be needed to display both previously verified hits.
    for _ in 0..150 {
        cx.run_until_parked();
        if cx.update(|_, cx| view.read(cx).reading.candidates.is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        cx.update(|_, cx| view.read(cx).reading.candidates.is_some()),
        "blocked initialize hid the previous result"
    );
    assert!(cx.debug_bounds("candidate-file-1").is_some());
    eprintln!(
        "cached reference list in virtual window: {:?}",
        start.elapsed()
    );
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Starting)
    });
    assert!(cx.update(|_, cx| matches!(
        view.read(cx).reading.route,
        Some(super::super::navigation_feedback::Route::Cached)
    )));
    // The remaining LSP request warms a cache. It must not cover the usable list.
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(cx.debug_bounds("navigation-progress").is_none());
    let card = cx.debug_bounds("symbol-candidate-card").unwrap();
    assert!(card.contains(&cx.debug_bounds("candidate-file-1").unwrap().center()));
    cx.simulate_keystrokes("down");
    fs::remove_file(&blocked).unwrap();
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Matched)
    });
    assert_eq!(cx.debug_bounds("symbol-candidate-card"), Some(card));
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.picked, 1);
        assert_eq!(s.reading.candidates.as_ref().unwrap().targets.len(), 2);
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == uses && s.session.offset() == uses.rfind("choose").unwrap()
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    fs::write(&blocked, "").unwrap();
    assert!(server.release_idle(Duration::ZERO));
    command_click_at(&view, cx, at + 1);
    // The next jump should see the refreshed single target immediately.
    poll_until(&view, cx, |s| {
        assert_ne!(server.report().phase, Phase::Failed);
        s.content_loaded && s.content == uses && s.session.offset() == uses.find("choose").unwrap()
    });
    fs::remove_file(&blocked).unwrap();
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Matched)
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    assert_eq!(status(), before);
    // A parked tab keeps its own checked result even though the LSP is new.
    let other = test_repo(&view, cx);
    let second = other.path().canonicalize().unwrap();
    poll_until(&view, cx, |s| s.root.as_ref() == Some(&second) && !s.busy);
    click(cx, "project-label-0");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == source && s.automatic_refresh.is_none()
    });
    click(cx, "close-project-1");
    fs::write(&blocked, "").unwrap();
    command_click_at(&view, cx, at + 2);
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == uses && s.session.offset() == uses.find("choose").unwrap()
    });
    fs::remove_file(&blocked).unwrap();
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Matched)
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    let changed = format!("// moved\n{uses}");
    fs::write(repo.path().join("b.go"), &changed).unwrap();
    let after_edit = status();
    command_click_at(&view, cx, at + 2);
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.content == changed
            && s.session.offset() == changed.find("choose").unwrap()
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    click(cx, "close-project-0");
    poll_until(&view, cx, |s| s.root.is_none());
    fs::remove_file(tools.path().join("only_first")).unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(repo.path().canonicalize().unwrap(), cx)));
    poll_until(&view, cx, |s| s.project_ready() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    command_click_at(&view, cx, at + 1);
    poll_until(&view, cx, |s| {
        s.reading
            .candidates
            .as_ref()
            .is_some_and(|r| r.targets.len() == 2)
    });
    assert_eq!(status(), after_edit);
}

#[gpui::test]
fn index_update_displaces_a_queued_cached_jump_before_it_can_open(cx: &mut TestAppContext) {
    use super::super::Response;
    use gpui::EntityInputHandler;
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let before = git(repo.path(), &["status", "--porcelain"]);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let point = cx.update(|w, cx| {
        let s = view.read(cx);
        let at = s.content.find("makeReport").unwrap() + 2;
        let rect = s.reading.bounds[0].get();
        s.reader.clone().update(cx, |r, cx| {
            r.bounds_for_range(at..at, rect, w, cx).unwrap().center()
        }) + point(px(0.), px(8.))
    });
    cx.simulate_click(point, Modifiers::default());
    // Split delivery from lookup to reproduce the small interval after
    // verification but before the window drains the worker channel.
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            let request = s.reading.jumps.request();
            let offset = s.reader.read(cx).cursor();
            s.sender
                .send(Response::Indexed(
                    s.repo_generation,
                    s.index_generation,
                    true,
                    Ok(1),
                ))
                .unwrap();
            s.sender
                .send(Response::Navigation {
                    key: s.session.key(),
                    seq: s.reading.serial,
                    preview: false,
                    offset,
                    cached: Some((Intent::Declaration, request.cancel)),
                    result: Err(anyhow::anyhow!("obsolete reply")),
                })
                .unwrap();
            s.poll(w, cx);
            assert!(s.reading.notice.is_none());
        })
    });
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.session.offset(), s.content.find("makeReport").unwrap());
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), before);
}
