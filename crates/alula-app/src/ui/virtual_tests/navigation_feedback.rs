use super::*;
use gpui::EntityInputHandler;
use std::{fs, time::Duration};

#[gpui::test]
fn misses_share_a_bottom_toast_in_reader_and_preview(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(
        repo.path().join("a.go"),
        "package demo\nfunc run(){ unknownCall() }\n",
    )
    .unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let miss = |cx: &mut gpui::VisualTestContext, preview: bool| {
        let pos = cx.update(|w, cx| {
            let s = view.read(cx);
            let input = if preview { &s.preview } else { &s.reader }.clone();
            let rect = s.reading.bounds[usize::from(preview)].get();
            let col = input.read(cx).value().find("unknownCall").unwrap() + 3;
            input
                .update(cx, |r, cx| r.bounds_for_range(col..col, rect, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        });
        cx.simulate_click(
            pos,
            Modifiers {
                platform: true,
                ..Default::default()
            },
        );
        poll_until(&view, cx, |s| !s.status.contains("正在分析"));
        let tip = cx.debug_bounds("navigation-miss").expect("missing bubble");
        let size = cx.update(|w, _| w.viewport_size());
        assert!((tip.center().x - size.width * 0.5).abs() < px(2.));
        assert!((tip.bottom() - (size.height - px(48.))).abs() < px(2.));
        cx.update(|_, cx| assert!(!view.read(cx).status.contains("未找到目标")));
        pos
    };
    let p = miss(cx, false);
    cx.simulate_click(p, Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).reading.notice.is_none()));
    cx.simulate_keystrokes("cmd-b");
    poll_until(&view, cx, |s| !s.status.contains("正在分析"));
    cx.update(|_, cx| assert!(view.read(cx).reading.notice.is_some()));
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(view.read(cx).reading.notice.is_none()));
    miss(cx, false);
    cx.simulate_event(ScrollWheelEvent {
        position: p,
        delta: ScrollDelta::Pixels(point(px(0.), px(-25.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).reading.notice.is_none()));
    miss(cx, false);
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.reading.notice.as_mut().unwrap().until = cx.background_executor().now();
            s.poll(w, cx);
            assert!(s.reading.notice.is_none());
        })
    });
    click(cx, "search-project");
    cx.simulate_input("a.go");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(180));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    miss(cx, true);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        assert!(view.read(cx).overlay == Overlay::Search && view.read(cx).reading.notice.is_none())
    });
    cx.simulate_keystrokes("escape");
}

#[gpui::test]
fn footer_distinguishes_enabled_from_fallback(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    assert!(cx.debug_bounds("lsp-waiting").is_none());
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.settings
                .lsp_commands
                .insert("go".into(), "/missing/gopls".into());
            s.reset_server();
            cx.notify()
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("lsp-waiting").is_some());
    let pos = cx.update(|w, cx| {
        let s = view.read(cx);
        let i = s.content.find("makeReport").unwrap() + 2;
        let rect = s.reading.bounds[0].get();
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        pos,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    assert!(
        cx.debug_bounds("lsp-fallback").unwrap().right()
            <= cx.debug_bounds("status-line").unwrap().left()
    );
    click(cx, "toggle-minimap");
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
}

#[cfg(unix)]
#[gpui::test]
fn server_start_query_empty_result_and_idle(cx: &mut TestAppContext) {
    use alula_code::navigation::lsp::Phase;
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("server.py");
    fs::write(&script,r#"import json,sys,time,pathlib
while True:
    header=sys.stdin.buffer.readline()
    if not header: break
    length=int(header.split(b':')[1])
    sys.stdin.buffer.readline()
    request=json.loads(sys.stdin.buffer.read(length))
    if 'id' not in request: continue
    init=request['method']=='initialize'
    gate=pathlib.Path('ready' if init else 'reply')
    while not gate.exists(): time.sleep(.01)
    data=json.dumps(dict(id=request['id'],jsonrpc='2.0',result={'capabilities':{}} if init else [])).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings
                .lsp_commands
                .insert("go".into(), format!("python3 '{}'", script.display()));
            s.reset_server();
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let p = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let i = s.content.find("makeReport").unwrap() + 1;
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        p,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    let mut initial = None;
    for (phase, id, gate) in [
        (Phase::Starting, "lsp-starting", "ready"),
        (Phase::Querying, "lsp-querying", "reply"),
    ] {
        poll_until(&view, cx, |s| s.reading.server_phase == Some(phase));
        assert!(cx.debug_bounds(id).is_some());
        if phase == Phase::Starting {
            cx.executor().advance_clock(Duration::from_millis(120));
            cx.run_until_parked();
            assert!(cx.debug_bounds("navigation-progress").is_none());
            assert!(cx.debug_bounds("symbol-candidate-card").is_none());
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
        let card = cx.debug_bounds("symbol-candidate-card").unwrap();
        let progress = cx.debug_bounds("navigation-progress").unwrap();
        assert!(card.contains(&progress.center()), "{phase:?}");
        assert!(card.top() > p.y && card.top() < p.y + px(36.));
        assert_eq!(*initial.get_or_insert(card), card, "{phase:?}");
        fs::write(repo.path().join(gate), "").unwrap();
    }
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    assert!(cx.debug_bounds("lsp-fallback").is_some());
    cx.update(|_, cx| {
        assert!(view.read(cx).reading.progress.is_none());
        let server = view.read(cx).server.as_ref().unwrap();
        assert_eq!(server.report().phase, Phase::Empty);
        assert!(server.release_idle(Duration::ZERO));
    });
    poll_until(&view, cx, |s| s.reading.server_phase == Some(Phase::Idle));
    assert!(cx.debug_bounds("lsp-idle").is_some());
}

#[gpui::test]
fn go_field_click_and_back_across_packages(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let root = repo.path();
    fs::create_dir(root.join("domain")).unwrap();
    fs::write(root.join("go.mod"), "module demo\ngo 1.19\n").unwrap();
    fs::write(root.join("go.work"), "go 1.25.1\nuse .\n").unwrap();
    let caller = "package demo\nimport d \"demo/domain\"\nfunc save(item d.Order){\n item.CreatedAt = 12\n item.UpdatedAt = 13\n}\n";
    let model = "package domain\ntype Other struct { CreatedAt int }\ntype Order struct {\n CreatedAt int\n UpdatedAt int\n}\n";
    fs::write(root.join("a.go"), caller).unwrap();
    fs::write(root.join("domain/types.go"), model).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    let server = std::env::var("ALULA_TEST_GOPLS").ok();
    for command in [None, Some("/missing/gopls")]
        .into_iter()
        .chain(server.as_deref().map(Some))
    {
        cx.update(|_, cx| {
            view.update(cx, |s, cx| {
                s.settings.lsp_enabled = command.is_some();
                if let Some(command) = command {
                    s.settings.lsp_commands.insert("go".into(), command.into());
                }
                s.reset_server();
                cx.notify();
            })
        });
        for name in ["CreatedAt", "UpdatedAt"] {
            let i = caller.find(name).unwrap() + 2;
            let pos = cx.update(|w, cx| {
                let s = view.read(cx);
                let rect = s.reading.bounds[0].get();
                s.reader
                    .clone()
                    .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                    .unwrap()
                    .center()
                    + point(px(0.), px(8.))
            });
            cx.simulate_click(
                pos,
                Modifiers {
                    platform: true,
                    ..Default::default()
                },
            );
            poll_until(&view, cx, |s| {
                assert!(s.content_loaded && (s.content == caller || s.content == model));
                s.content_loaded
                    && s.content == model
                    && s.reading.pending.is_none()
                    && s.session.offset() == model.rfind(name).unwrap()
            });
            cx.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(
                    s.selected.as_deref(),
                    Some(std::path::Path::new("domain/types.go"))
                );
                assert!(s.reading.notice.is_none());
                assert_eq!(s.reader.read(cx).cursor(), model.rfind(name).unwrap());
                if let Some(client) = s.server.as_ref() {
                    eprintln!("{name}: {}", client.status());
                }
            });
            if let Some(cmd) = command {
                let id = if cmd == "/missing/gopls" {
                    "lsp-fallback"
                } else {
                    "lsp-matched"
                };
                assert!(cx.debug_bounds(id).is_some());
            }
            cx.simulate_keystrokes("alt-cmd-left");
            cx.run_until_parked();
            cx.update(|_, cx| {
                assert!(view.read(cx).content_loaded && view.read(cx).content == model)
            });
            poll_until(&view, cx, |s| {
                s.content_loaded && s.content == caller && s.reading.pending.is_none()
            });
        }
    }
}

#[gpui::test]
fn go_forwarded_call_opens_repository_method(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let root = tmp.path();
    let service = "package demo\nimport api \"sample/contracts\"\ntype Facade struct{ store api.Store }\nfunc(r *Facade) Load(i int) int {\n return r.store.Load(i)\n}\n";
    fs::write(root.join("a.go"), service).unwrap();
    fs::write(root.join("go.mod"), "module sample\n").unwrap();
    fs::create_dir(root.join("contracts")).unwrap();
    fs::create_dir(root.join("data")).unwrap();
    fs::write(root.join("contracts/api.go"),"package contracts\nimport \"sample/data\"\ntype Store interface{Load(id int) int}\nfunc Default() Store {return data.New()}\n").unwrap();
    fs::write(root.join("data/backend.go"),"package data\ntype DB struct{}\nfunc New() *DB{return &DB{}}\nfunc(d *DB) Load(i int) int {return i}\n").unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() >= 5);
    for alt in [false, true] {
        cx.update(|_, cx| view.update(cx, |s, cx| s.select_file("a.go".into(), cx)));
        poll_until(&view, cx, |s| s.content_loaded && s.content == service);
        let p = cx.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let input = s.reader.clone();
            let pos = service.find(".Load").unwrap() + 3;
            let b = input
                .update(cx, |r, cx| r.bounds_for_range(pos..pos, rect, w, cx))
                .unwrap();
            b.center() + point(px(0.), px(8.))
        });
        let mods = Modifiers {
            alt,
            platform: true,
            ..Default::default()
        };
        cx.simulate_mouse_down(p, gpui::MouseButton::Left, mods);
        cx.simulate_mouse_up(p, gpui::MouseButton::Left, mods);
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content.starts_with("package data")
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(
                s.selected.as_deref(),
                Some(std::path::Path::new("data/backend.go"))
            );
            assert_eq!(s.reader.read(cx).cursor_position().line, 3);
        });
    }
}

#[gpui::test]
fn php_clicks_keyboard_candidates_and_preview(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = test_repo(&view, cx);
    let source = format!(
        "<?php\nLibrary::singleton()->lookup(1);\nfunction run(Store $s) {{ $s->lookup(2); }}\n{}",
        "// more\n".repeat(80)
    );
    let caller = source.as_str();
    let body = "<?php\nclass Library implements Store {\n static function singleton(): self { return new self(); }\n function lookup($key) {}\n}\n";
    for (path, text) in [
        ("caller.php", caller),
        ("library.php", body),
        (
            "store.php",
            "<?php interface Store { function lookup($key); }",
        ),
        (
            "second.php",
            "<?php class Second implements Store { function lookup($key) {} }",
        ),
        (
            "unrelated.php",
            "<?php class Other { function lookup($key) {} }",
        ),
    ] {
        fs::write(tmp.path().join(path), text).unwrap();
    }
    let status = || {
        std::process::Command::new("git")
            .current_dir(tmp.path())
            .args(["status", "--porcelain"])
            .output()
            .unwrap()
            .stdout
    };
    let before = status();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() >= 7);
    cx.update(|_, cx| view.update(cx, |s, cx| s.select_file("caller.php".into(), cx)));
    let wait_caller = |cx: &mut gpui::VisualTestContext| {
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content == caller && s.reading.pending.is_none()
        })
    };
    let jump = |cx: &mut gpui::VisualTestContext, preview: bool, alt: bool, last: bool| {
        let p = cx.update(|w, cx| {
            let s = view.read(cx);
            let input = if preview { &s.preview } else { &s.reader }.clone();
            let bounds = s.reading.bounds[usize::from(preview)].get();
            let i = if last {
                caller.rfind("lookup")
            } else {
                caller.find("lookup")
            }
            .unwrap()
                + 2;
            input
                .update(cx, |r, cx| r.bounds_for_range(i..i, bounds, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        });
        cx.simulate_click(
            p,
            Modifiers {
                platform: true,
                alt,
                ..Default::default()
            },
        );
    };
    let wait_body = |cx: &mut gpui::VisualTestContext| {
        poll_until(&view, cx, |s| {
            assert!(s.reading.notice.is_none());
            s.content_loaded
                && s.content == body
                && s.session.offset() == body.find("lookup").unwrap()
        })
    };
    wait_caller(cx);
    let center = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    for delta in [-280., 280.] {
        cx.simulate_event(ScrollWheelEvent {
            position: center,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(view.read(cx).viewport.row_y(false, 1) > 0., delta > 0.));
    }
    for alt in [true, false] {
        wait_caller(cx);
        jump(cx, false, alt, false);
        wait_body(cx);
        cx.simulate_keystrokes("alt-cmd-left");
    }
    wait_caller(cx);
    jump(cx, false, true, true);
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx)
                .reading
                .candidates
                .as_ref()
                .unwrap()
                .targets
                .len(),
            2
        )
    });
    let blank = cx.update(|_, cx| {
        view.read(cx).reading.bounds[0].get().bottom_right() - point(px(32.), px(32.))
    });
    cx.simulate_click(blank, Modifiers::default());
    cx.update(|_, cx| assert!(view.read(cx).reading.candidates.is_none()));
    jump(cx, false, true, true);
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("alt-cmd-b");
    poll_until(&view, cx, |s| s.reading.candidates.is_some());
    cx.simulate_keystrokes("down enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("class Second")
    });
    cx.simulate_keystrokes("alt-cmd-left");
    wait_caller(cx);
    click(cx, "search-project");
    cx.simulate_input("caller.php");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    jump(cx, true, true, false);
    poll_until(&view, cx, |s| {
        s.reading
            .preview
            .as_ref()
            .is_some_and(|t| t.position.row == 3)
            && s.lookup.pending_preview.is_none()
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).preview.read(cx).value().to_string(), body));
    cx.simulate_keystrokes("enter");
    wait_body(cx);
    cx.simulate_keystrokes("alt-f7");
    wait_caller(cx);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).session.offset(),
            caller.find("lookup").unwrap()
        )
    });
    cx.simulate_keystrokes("alt-cmd-left");
    wait_body(cx);
    cx.simulate_keystrokes("alt-cmd-right");
    wait_caller(cx);
    assert_eq!(status(), before);
}

#[cfg(unix)]
#[gpui::test]
fn go_lsp_distinguishes_contracts_from_bodies_and_mock_methods(cx: &mut TestAppContext) {
    use alula_code::navigation::{Evidence, Role, lsp::Phase};
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("dispatch.py");
    let caller = "package demo\ntype Store interface {\n Load(key string) interface{}\n}\nfunc read(s Store) { s.Load(\"k\") }\n";
    let body = "package demo\ntype Disk struct{}\nfunc (d *Disk) Load(key string) interface { } {return nil}\n";
    let mock = "package demo\ntype MockStore struct{}\nfunc (m MockStore) Load(key string) interface{} {return nil}\n";
    for (file, text) in [("a.go", caller), ("b.go", body), ("store_mock.go", mock)] {
        fs::write(repo.path().join(file), text).unwrap();
    }
    let status = || {
        std::process::Command::new("git")
            .current_dir(repo.path())
            .args(["status", "--porcelain"])
            .output()
            .unwrap()
            .stdout
    };
    let before = status();
    fs::write(
        &script,
        r#"import json,sys,pathlib,time
def location(file):
    path=pathlib.Path(file).absolute()
    col=path.read_text().splitlines()[2].index('Load')
    return dict(uri=path.as_uri(),range={'start':{'line':2,'character':col}})
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in msg: continue
    if msg['method']=='initialize':
        while pathlib.Path(__file__).with_suffix('.hold').exists(): time.sleep(.01)
        result={'capabilities':{}}
    elif msg['method']=='textDocument/definition': result=location('a.go')
    else: result=[location(f) for f in ('a.go','store_mock.go','b.go')]
    data=json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#,
    )
    .unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("go".into(), format!("python3 '{}'", script.display()));
            s.reset_server();
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    let position = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let i = caller.rfind("Load").unwrap() + 1;
            s.reader
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        })
    };
    let pos = position(cx);
    cx.simulate_click(
        pos,
        Modifiers {
            platform: true,
            alt: true,
            ..Default::default()
        },
    );
    let implementations = |cx: &mut gpui::VisualTestContext| {
        poll_until(&view, cx, |s| s.reading.candidates.is_some());
        cx.update(|_, cx| {
            let r = view.read(cx).reading.candidates.as_ref().unwrap();
            assert_eq!(r.targets.len(), 2, "{r:?}");
            assert_eq!(super::super::candidates::result_kind(r), "实现");
            for (target, (role, text)) in r
                .targets
                .iter()
                .zip([(Role::Implementation, body), (Role::Mock, mock)])
            {
                assert_eq!(target.role, role, "{target:?}");
                assert_eq!(target.evidence, Evidence::LanguageServer);
                assert!(target.verify(text));
                assert_eq!(target.position.offset(text), text.find("Load"));
            }
        });
        for id in ["candidate-role-0", "candidate-role-1"] {
            let badge = cx.debug_bounds(id).unwrap();
            assert!(
                badge.size.width > px(8.) && badge.size.height > px(8.),
                "{id}: {badge:?}"
            );
        }
    };
    implementations(cx);
    cx.simulate_keystrokes("down enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == mock && s.session.offset() == mock.find("Load").unwrap()
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.content == caller
            && s.session.offset() >= caller.rfind("Load").unwrap()
    });
    cx.simulate_keystrokes("alt-cmd-b");
    implementations(cx);
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == body && s.session.offset() == body.find("Load").unwrap()
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    // Declaration navigation still opens the interface. Its gutter and
    // context menu must not offer the declaration as its own implementation.
    cx.simulate_keystrokes("cmd-b");
    poll_until(&view, cx, |s| {
        s.session.offset() == caller.find("Load").unwrap()
            && s.drawers.go_jump(2).is_some_and(|(_, arrow)| arrow == "↓")
    });
    let gutter = cx.debug_bounds("source-gutter").unwrap();
    let y = cx.update(|_, cx| view.read(cx).viewport.row_y(false, 2) + 6.);
    cx.simulate_click(
        point(gutter.right() - px(8.), gutter.top() + px(y)),
        Modifiers::default(),
    );
    implementations(cx);
    cx.simulate_keystrokes("escape");
    let location = cx.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let i = caller.find("Load").unwrap() + 1;
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_mouse_down(location, gpui::MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(location, gpui::MouseButton::Right, Modifiers::default());
    click(cx, "menu-implementation");
    implementations(cx);
    cx.simulate_keystrokes("escape");
    // An explicit click starts the released server even with preload off.
    // The verified method set is available while initialize is blocked.
    let server = cx.update(|_, cx| view.read(cx).server.clone().unwrap());
    let hold = script.with_extension("hold");
    fs::write(&hold, "").unwrap();
    // Exercise a cold request with no prior cached locations.
    cx.update(|_, cx| view.update(cx, |s, _| s.reading.jumps.clear()));
    assert!(server.release_idle(Duration::ZERO));
    poll_until(&view, cx, |s| s.reading.server_phase == Some(Phase::Idle));
    let blank = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    cx.simulate_click(blank, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(500));
    assert_eq!(server.report().phase, Phase::Idle);
    let pos = position(cx);
    cx.simulate_click(
        pos,
        Modifiers {
            platform: true,
            alt: true,
            ..Default::default()
        },
    );
    cx.update(|_, cx| {
        let offset = view.read(cx).reader.read(cx).cursor();
        assert!(
            (caller.rfind("Load").unwrap()..caller.rfind("Load").unwrap() + 4).contains(&offset),
            "{offset} {caller}"
        );
    });
    poll_until(&view, cx, |s| {
        assert!(
            matches!(server.report().phase, Phase::Idle | Phase::Starting),
            "server={:?}, file={:?}, status={}, results={:?}",
            server.report(),
            s.selected,
            s.status,
            s.reading.candidates
        );
        s.reading.candidates.is_some() && s.reading.server_phase == Some(Phase::Starting)
    });
    cx.simulate_keystrokes("down");
    fs::remove_file(&hold).unwrap();
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Matched)
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        let r = s.reading.candidates.as_ref().unwrap();
        assert!(r.server.is_none() && r.verified_jump());
        assert_eq!(r.targets.len(), 2);
        assert_eq!(r.targets[s.reading.picked].role, Role::Mock);
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content == mock && s.session.offset() == mock.find("Load").unwrap()
    });
    assert_eq!(status(), before);
}

#[cfg(unix)]
#[gpui::test]
fn lsp_preload_opens_once_and_reuses_for_click(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let _repo = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("probe.py");
    let record = tools.path().join("opened");
    fs::write(&script,r#"import json,sys,pathlib,os
record=pathlib.Path(__file__).with_name('opened')
opened=None
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(size))
    method=msg.get('method')
    if method=='textDocument/didOpen':
        assert not opened
        opened=msg['params']['textDocument']['uri']
        record.with_suffix('.document').touch()
    if method=='textDocument/didClose': opened=None
    if 'id' not in msg:continue
    if method=='initialize':
        while record.with_suffix('.hold').exists():
            import time
            time.sleep(.01)
        record.write_text(os.environ['GOMEMLIMIT']+' '+str(os.getpid()))
        result={'capabilities':{}}
    else:
        assert opened==msg['params']['textDocument']['uri']
        result=[dict(uri=pathlib.Path('b.go').absolute().as_uri(),range={'start':{'line':1,'character':5}})]
    data=json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_memory_mib = 1024;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("go".into(), format!("python3 '{}'", script.display()));
            s.reset_server();
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert!(!record.exists());
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-languages");
    click(cx, "lsp-preload");
    assert!(!record.exists());
    cx.simulate_keystrokes("escape");
    cx.executor().advance_clock(Duration::from_millis(500));
    poll_until(&view, cx, |s| {
        s.server.as_ref().unwrap().process_id().is_some() && record.exists()
    });
    assert!(!record.with_extension("document").exists());
    let (point, pid) = cx.update(|w, cx| {
        let s = view.read(cx);
        let pid = s.server.as_ref().unwrap().process_id().unwrap();
        let i = s.content.find("makeReport").unwrap() + 2;
        let bounds = s.reading.bounds[0].get();
        (
            s.reader
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(i..i, bounds, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.)),
            pid,
        )
    });
    assert_eq!(
        fs::read_to_string(&record).unwrap(),
        format!("768MiB {pid}")
    );
    cx.simulate_click(
        point,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    assert!(record.with_extension("document").is_file());
    assert!(cx.debug_bounds("lsp-matched").is_some());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).server.as_ref().unwrap().process_id(),
            Some(pid)
        )
    });
    // Resume reading after idle without leaving the file. A blocked initialize
    // must not hold up a locally verified jump, nor later change its target.
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    let client = cx.update(|_, cx| view.read(cx).server.clone().unwrap());
    use alula_code::navigation::lsp::Phase;
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let hold = record.with_extension("hold");
    fs::write(&hold, "").unwrap();
    assert!(client.release_idle(Duration::ZERO));
    poll_until(&view, cx, |s| s.reading.server_phase == Some(Phase::Idle));
    cx.simulate_event(ScrollWheelEvent {
        position: point,
        delta: ScrollDelta::Pixels(gpui::point(px(0.), px(-20.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Starting)
    });
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(cx.debug_bounds("navigation-progress").is_none());
    assert!(cx.debug_bounds("symbol-candidate-card").is_none());
    cx.simulate_keystrokes("cmd-b");
    poll_until(&view, cx, |s| {
        assert_eq!(client.report().phase, Phase::Starting);
        s.content_loaded && s.content.contains("func makeReport")
    });
    fs::remove_file(&hold).unwrap();
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Matched)
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.reader.read(cx).cursor(),
            s.content.find("makeReport").unwrap()
        );
    });
    // The local single-target jump must not cancel the LSP answer behind it.
    // The same keyboard query can now use the result even across another release.
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
    fs::write(&hold, "").unwrap();
    assert!(client.release_idle(Duration::ZERO));
    cx.simulate_keystrokes("cmd-b");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    cx.update(|_, cx| {
        assert!(matches!(
            view.read(cx).reading.route,
            Some(super::super::navigation_feedback::Route::Cached)
        ))
    });
    fs::remove_file(&hold).unwrap();
    poll_until(&view, cx, |s| {
        s.reading.server_phase == Some(Phase::Matched)
    });
}

#[gpui::test]
fn php_local_command_click_keyboard_and_back(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let text = "<?php\nfunction first($options) { return $options; }\nfunction listItems($options = []) {\n    $size = $options['size'];\n    return $size;\n}\n";
    fs::write(repo.path().join("local.php"), text).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| {
        !s.busy && s.files.contains(&"local.php".into())
    });
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("php".into(), "/missing/server".into());
            s.reset_server();
            s.select_file("local.php".into(), cx);
        })
    });
    poll_until(&view, cx, |s| s.content_loaded && s.content == text);
    let declaration = text.find("$options =").unwrap();
    let usage = text.find("$options[").unwrap();
    let p = cx.update(|w, cx| {
        let s = view.read(cx);
        let i = usage + 3;
        let bounds = s.reading.bounds[0].get();
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, bounds, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        p,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    let expect = |cx: &mut gpui::VisualTestContext, offset| {
        poll_until(&view, cx, |s| {
            assert!(
                s.reading.notice.is_none() && s.reading.candidates.is_none(),
                "want {offset}, got {} at {} {:?} {:?}",
                s.session.offset(),
                s.status,
                s.reading.notice.as_ref().map(|n| &n.text),
                s.reading.candidates
            );
            s.content_loaded && s.content == text && s.session.offset() == offset
        });
    };
    expect(cx, declaration);
    assert!(cx.debug_bounds("lsp-builtin").is_some());
    cx.simulate_keystrokes("alt-f7");
    expect(cx, usage);
    cx.simulate_keystrokes("alt-cmd-left");
    expect(cx, declaration);
    cx.simulate_keystrokes("alt-cmd-right");
    expect(cx, usage);
    cx.simulate_keystrokes("cmd-b");
    expect(cx, declaration);
    assert!(cx.debug_bounds("lsp-fallback").is_none());
}

#[gpui::test]
fn missing_go_dependency_explains_version_at_click(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(
        repo.path().join("go.mod"),
        "module demo\nrequire fixture.invalid/prices v1.2.3\n",
    )
    .unwrap();
    fs::write(
        repo.path().join("a.go"),
        "package demo\nimport \"fixture.invalid/prices\"\nfunc run(){prices.Lookup()}\n",
    )
    .unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("go".into(), "/missing/gopls".into());
            s.reset_server();
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let p = cx.update(|w, cx| {
        let s = view.read(cx);
        let i = s.content.find("Lookup").unwrap() + 2;
        let rect = s.reading.bounds[0].get();
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        p,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, cx, |s| s.reading.notice.is_some());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reading.notice.as_ref().unwrap().text,
            "请先下载 prices@v1.2.3"
        )
    });
    assert!(cx.debug_bounds("lsp-missing-module").is_some());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("navigation-miss").is_none());
}

#[cfg(unix)]
#[gpui::test]
fn go_implementation_click_distinguishes_method_bodies_and_interfaces(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("go.py");
    let calls = tools.path().join("requests");
    let text = "package demo\ntype Worker struct{}\ntype Gate interface { Allow() bool }\nfunc (w *Worker) run(g Gate) {\n    ok := w.checkAccess(\n        1)\n    if ok { g.Allow() }\n}\nfunc (w *Worker) checkAccess(n int) bool { return n > 0 }\nfunc (w *Worker) Allow() bool { return true }\nvar items []Worker\nvar gates []Gate\n";
    fs::write(repo.path().join("a.go"), text).unwrap();
    fs::write(repo.path().join("go.mod"), "module demo\ngo 1.19\n").unwrap();
    fs::write(&script,r#"import json,sys,pathlib
record=pathlib.Path(__file__).with_name('requests')
ready=False
while header:=sys.stdin.buffer.readline():
    length=int(header.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(length))
    if 'id' not in msg: continue
    method=msg['method']
    if method=='initialize': result={'capabilities':{}}
    else:
        req=msg['params']
        row=req['position']['line']
        with record.open('a') as log: print(row,method,file=log)
        impl=method=='textDocument/implementation'
        if row==10:
            target=None if impl else (1,5)
        elif row==11:
            target=(1,5) if impl else (2,5)
        elif row==4:
            target=None if impl else (8,17)
        elif impl:
            target=(9,17) if ready else None
            ready=True
        else:
            target=(2,22)
        result=[] if not target else [dict(uri=req['textDocument']['uri'],range={'start':{'line':target[0],'character':target[1]}})]
    data=json.dumps(dict(id=msg['id'],jsonrpc='2.0',result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("go".into(), format!("python3 '{}'", script.display()));
            s.settings
                .shortcuts
                .insert("implementation".into(), "force-click".into());
            s.shortcut_runtime = crate::shortcuts::Runtime::new(&s.settings.shortcuts);
            s.reset_server();
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == text);
    let jump = |cx: &mut gpui::VisualTestContext, token: &str, alt: bool, preview: bool| {
        let pos = cx.update(|w, cx| {
            let s = view.read(cx);
            let input = if preview { &s.preview } else { &s.reader };
            let rect = s.reading.bounds[usize::from(preview)].get();
            let i = text.find(token).unwrap() + 3;
            input
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                .unwrap()
                .center()
                + point(px(0.), px(8.))
        });
        cx.simulate_click(
            pos,
            Modifiers {
                platform: true,
                alt,
                ..Default::default()
            },
        );
    };
    for (token, alt, dest) in [
        (".checkAccess", true, "checkAccess(n"),
        (".checkAccess", false, "checkAccess(n"),
        (".Allow", false, "Allow() bool }"),
        (".Allow", true, "Allow() bool {"),
        ("[]Worker", true, "Worker struct"),
        ("[]Worker", false, "Worker struct"),
        ("[]Gate", true, "Worker struct"),
        ("[]Gate", false, "Gate interface"),
    ] {
        if token == ".Allow" && alt {
            // Start cold. The interface's first implementation reply is empty.
            cx.update(|_, cx| view.update(cx, |s, _| s.reset_server()));
        }
        jump(cx, token, alt, false);
        poll_until(&view, cx, |s| {
            s.session.offset() == text.find(dest).unwrap() && s.reading.pending.is_none()
        });
        assert!(
            cx.debug_bounds("lsp-matched").is_some(),
            "{:?}",
            fs::read_to_string(&calls)
        );
        cx.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, cx, |s| {
            s.session.offset().abs_diff(text.find(token).unwrap() + 3) < 2
        });
    }
    click(cx, "search-project");
    cx.simulate_input("a.go");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, cx, |s| {
        s.reading.preview.is_some() && s.lookup.pending_preview.is_none()
    });
    jump(cx, ".checkAccess", true, true);
    poll_until(&view, cx, |s| {
        s.reading
            .preview
            .as_ref()
            .is_some_and(|t| t.position.row == 8)
            && s.lookup.pending_preview.is_none()
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.session.offset() == text.find("checkAccess(n").unwrap()
    });
    let log = fs::read_to_string(&calls).unwrap();
    assert!(!log.contains("4 textDocument/implementation"), "{log}");
    assert!(!log.contains("10 textDocument/implementation"), "{log}");
    assert!(log.contains("11 textDocument/implementation"), "{log}");
    assert_eq!(
        log.matches("6 textDocument/implementation").count(),
        2,
        "{log}"
    );
}

// Opt in with the same trusted checkout and cases as the navigation harness.
// Exercise a scrolled symbol through pointer events and navigation history.
#[gpui::test]
fn go_workspace_implementation_click(cx: &mut TestAppContext) {
    let Some(cases) = std::env::var_os("ALULA_GO_CLICK_CASES") else {
        return;
    };
    let root = fs::canonicalize(std::env::var_os("ALULA_WORKSPACE").unwrap()).unwrap();
    let cases = fs::read_to_string(cases).unwrap();
    let fields = cases
        .lines()
        .next()
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>();
    let [src, line, name, dst, row, "implementation"] = fields[..] else {
        panic!("expected an implementation case")
    };
    let text = alula_code::read_text(&root, std::path::Path::new(src), 8 * 1024 * 1024).unwrap();
    let expected =
        alula_code::read_text(&root, std::path::Path::new(dst), 8 * 1024 * 1024).unwrap();
    let locate = |text: &str, row: &str| {
        let row = row.parse::<usize>().unwrap() - 1;
        let start = alula_code::navigation::Position { row, byte: 0 }
            .offset(text)
            .unwrap();
        let byte = text[start..].lines().next().unwrap().find(name).unwrap();
        (row, start + byte)
    };
    let (from, at) = locate(&text, line);
    let (to, body) = locate(&expected, row);
    let (view, cx) = workspace(cx);
    cx.simulate_resize(size(px(1550.), px(840.)));
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_memory_mib =
                std::env::var("ALULA_LIMIT").map_or(2048, |n| n.parse().unwrap());
            s.open(root, cx);
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    cx.update(|_, cx| view.update(cx, |s, cx| s.select_file(src.into(), cx)));
    poll_until(&view, cx, |s| s.content_loaded && s.content == text);
    cx.update(|w, cx| view.update(cx, |s, cx| s.reveal_source_position(at - 1, w, cx)));
    cx.run_until_parked();
    for alt in [true, false, true] {
        let p = cx.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let y = rect.top() + px(s.viewport.row_y(false, from) + s.viewport.row_height() / 2.);
            let i = text[..at].encode_utf16().count() + name.encode_utf16().count() / 2;
            let x = s
                .reader
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                .unwrap()
                .center()
                .x;
            assert!(rect.contains(&point(x, y)), "{x:?} {y:?} {rect:?}");
            point(x, y)
        });
        cx.simulate_click(
            p,
            Modifiers {
                platform: true,
                alt,
                ..Default::default()
            },
        );
        poll_until(&view, cx, |s| {
            assert!(
                s.reading.notice.is_none(),
                "{:?}",
                s.reading.notice.as_ref().map(|n| &n.text)
            );
            s.content_loaded
                && s.selected.as_deref() == Some(std::path::Path::new(dst))
                && s.content == expected
                && s.session.offset() == body
                && s.reading.pending.is_none()
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            assert_eq!(s.reader.read(cx).cursor(), body);
            let y = px(s.viewport.row_y(false, to));
            assert!(y >= px(0.) && y < rect.size.height);
            eprintln!(
                "alt={alt} {line} -> {row} {}",
                s.server.as_ref().unwrap().status()
            );
        });
        assert!(cx.debug_bounds("lsp-matched").is_some());
        cx.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, cx, |s| {
            s.content_loaded
                && s.selected.as_deref() == Some(std::path::Path::new(src))
                && s.content == text
                && (at..at + name.len()).contains(&s.session.offset())
                && s.reading.pending.is_none()
        });
    }
    cx.simulate_keystrokes("alt-cmd-b");
    poll_until(&view, cx, |s| {
        s.content_loaded
            && s.selected.as_deref() == Some(std::path::Path::new(dst))
            && s.content == expected
            && s.session.offset() == body
            && s.reading.pending.is_none()
    });
    assert!(cx.debug_bounds("lsp-matched").is_some());
}

pub(super) fn command_click_at(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
    offset: usize,
) {
    let pos = cx.update(|w, cx| {
        let s = view.read(cx);
        let bounds = s.reading.bounds[0].get();
        let i = s.content[..offset].encode_utf16().count();
        s.reader
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(i..i, bounds, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    cx.simulate_click(
        pos,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
}

#[gpui::test]
fn go_package_values_click_uses_and_return(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let text = "package demo\nvar (\n    tablePrefix = \"item_\"\n)\nconst (\n    itemLimit = 42\n)\nfunc compose() string { return tablePrefix }\nfunc max() int { return itemLimit }\n";
    fs::write(repo.path().join("a.go"), text).unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == text);
    let expect = |cx: &mut gpui::VisualTestContext, offset| {
        poll_until(&view, cx, |s| {
            assert!(
                s.reading.notice.is_none() && s.reading.candidates.is_none(),
                "{} {:?}",
                s.status,
                s.reading.candidates
            );
            s.reading.pending.is_none() && s.content == text && s.session.offset() == offset
        });
        cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), offset));
    };
    for name in ["tablePrefix", "itemLimit"] {
        let definition = text.find(name).unwrap();
        let usage = text.rfind(name).unwrap();
        command_click_at(&view, cx, definition + 2);
        expect(cx, usage);
        command_click_at(&view, cx, usage + 2);
        expect(cx, definition);
        cx.simulate_keystrokes("alt-f7");
        expect(cx, usage);
        cx.simulate_keystrokes("alt-cmd-left");
        expect(cx, definition);
    }
}

#[gpui::test]
fn composer_psr4_click_inherited_static_and_return(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let root = repo.path().canonicalize().unwrap();
    let entry = "<?php\nuse Lib\\Row;\nclass LocalRecord extends Row {}\nLocalRecord::singleton()->write();\n";
    let base = "<?php namespace Lib;\nabstract class Factory {\n public static function singleton() {return new static();}\n}\n";
    let folder = root.join("vendor/acme/lib");
    let dest = folder.join("src/Factory.php");
    fs::create_dir_all(folder.join("src")).unwrap();
    fs::write(root.join(".git/info/exclude"), "vendor/\n").unwrap();
    fs::write(
        folder.join("composer.json"),
        r#"{"name":"acme/lib","autoload":{"psr-4":{"Lib\\":"src/"}}}"#,
    )
    .unwrap();
    fs::write(
        folder.join("src/Row.php"),
        "<?php namespace Lib; class Row extends Factory { function write() {} }",
    )
    .unwrap();
    fs::write(&dest, base).unwrap();
    fs::write(root.join("entry.php"), entry).unwrap();
    let status = || {
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["status", "--porcelain"])
            .output()
            .unwrap()
            .stdout
    };
    let before = status();
    click(cx, "refresh");
    poll_until(&view, cx, |s| {
        !s.busy && s.files.contains(&"entry.php".into())
    });
    cx.update(|_, cx| view.update(cx, |s, cx| s.select_file("entry.php".into(), cx)));
    let wait = |cx: &mut gpui::VisualTestContext| {
        poll_until(&view, cx, |s| s.content_loaded && s.content == entry)
    };
    wait(cx);
    for _ in 0..2 {
        command_click_at(&view, cx, entry.find("singleton").unwrap() + 3);
        poll_until(&view, cx, |s| {
            assert!(
                s.reading.notice.is_none(),
                "{} {:?}",
                s.status,
                s.reading.notice.as_ref().map(|n| &n.text)
            );
            s.content_loaded && s.selected.as_ref() == Some(&dest) && s.content == base
        });
        cx.simulate_keystrokes("cmd-e");
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(!s.can_edit_source() && !s.tools.editing);
            assert_eq!(s.reading.sources[&dest].git_path(), None);
            assert_eq!(s.reader.read(cx).cursor(), base.find("singleton").unwrap());
        });
        cx.simulate_keystrokes("alt-cmd-left");
        wait(cx);
    }
    assert_eq!(fs::read_to_string(dest).unwrap(), base);
    assert_eq!(status(), before);
}
