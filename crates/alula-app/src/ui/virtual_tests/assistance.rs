use super::*;
use gpui::EntityInputHandler;
use std::fs;

#[gpui::test]
fn yaml_assistance(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(
        repo.path().join("config.yml"),
        "root:  \n    key:   value  # keep  \n",
    )
    .unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content_loaded);
    let text = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
    };
    let before = text(cx);
    cx.simulate_keystrokes("cmd-e alt-shift-f");
    cx.run_until_parked();
    assert_eq!(text(cx), "root:\n  key: value  # keep\n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(cx), before);
    click(cx, "format-document");
    assert_eq!(text(cx), "root:\n  key: value  # keep\n");
    cx.simulate_keystrokes("cmd-z cmd-down");
    cx.simulate_input("next");
    cx.simulate_input(":");
    cx.simulate_input(" ");
    assert!(text(cx).ends_with("next: "));
    cx.simulate_keystrokes("enter");
    assert!(text(cx).ends_with("next:\n  "), "{:?}", text(cx));
    cx.simulate_input("- ");
    cx.simulate_keystrokes("enter");
    assert!(text(cx).ends_with("-\n    "), "{:?}", text(cx));
    cx.simulate_keystrokes("cmd-a");
    cx.update(|w, cx| {
        view.read(cx).reader.clone().update(cx, |r, cx| {
            r.replace_text_in_range(None, "a:  b  \n    k:   v   \n", w, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(text(cx), "a: b\n  k: v\n");
    cx.simulate_input("next:[");
    cx.simulate_keystrokes("enter");
    assert!(text(cx).ends_with("next: [\n  \n]"), "{:?}", text(cx));
    cx.simulate_keystrokes("cmd-z");
    assert!(text(cx).ends_with("next: []"), "{:?}", text(cx));
}

#[cfg(unix)]
#[gpui::test]
fn server_assistance(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("assist.py");
    let log = tools.path().join("log");
    fs::write(&script,r#"import json,sys,pathlib
log=pathlib.Path(__file__).with_name('log')
while True:
    header=sys.stdin.buffer.readline()
    if not header: break
    length=int(header.split(b':')[1])
    sys.stdin.buffer.readline()
    request=json.loads(sys.stdin.buffer.read(length))
    m=request['method']
    with log.open('a') as out: print(json.dumps(request),file=out)
    if 'id' not in request: continue
    result=None
    if m=='initialize':
        result={'capabilities':{'textDocumentSync':{'change':2,'save':True},'completionProvider':{'triggerCharacters':['.']},'signatureHelpProvider':{'triggerCharacters':['(',',']},'documentFormattingProvider':True}}
    if m=='textDocument/completion':
        result={'items':[{'label':'print','kind':3,'insertText':'print(${1:arg})$0','insertTextFormat':2,'detail':'demo'},{'label':'private','kind':14},
            {'label':'Print','kind':3,'detail':'func(a ...any) (n int, err error)'},
            {'label':'Printf','kind':3,'detail':'func(format string, a ...any) (n int, err error)'},
            {'label':'Long','kind':2,'detail':'func('+'string, '*30+') error'}]}
    if m=='textDocument/signatureHelp':
        result={'signatures':[{'label':'print(a, b)','parameters':[{'label':'a'},{'label':'b'}]}],'activeParameter':int(request['params']['context']['triggerCharacter']==',')}
    if m=='textDocument/formatting':
        result=[{'range':{'start':{'line':0,'character':0},'end':{'line':0,'character':0}},'newText':'// formatted\n'}]
    data=json.dumps(dict(id=request['id'],jsonrpc='2.0',result=result)).encode()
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
            s.reset_server();
        })
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("ctrl-space alt-shift-f");
    cx.run_until_parked();
    assert!(!log.exists());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.assistance.is_none() && s.reader.read(cx).edit_filter.is_none());
    });
    cx.simulate_keystrokes("cmd-e cmd-down");
    let wait = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        for _ in 0..400 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(75));
            cx.run_until_parked();
            if cx.debug_bounds(id).is_some()
                && cx.update(|_, cx| {
                    let s = view.read(cx);
                    if id == "completion-menu" {
                        s.reader.read(cx).completion_visible(cx)
                    } else {
                        s.assistance.as_ref().is_some_and(|a| a.signature.is_some())
                    }
                })
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("missing {id} {:?}", fs::read_to_string(&log));
    };
    cx.simulate_input("p");
    cx.simulate_keystrokes("escape");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    poll_until(&view, cx, |_| {
        fs::read_to_string(&log).is_ok_and(|s| s.contains("didChange"))
    });
    cx.simulate_input("r");
    wait(cx, "completion-menu");
    let menu = cx.debug_bounds("completion-menu").unwrap();
    let page = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    assert!(page.contains(&menu.center()));
    assert!(
        menu.size.width >= px(480.) && menu.size.width <= px(560.),
        "{menu:?}"
    );
    let detail = cx.debug_bounds("completion-detail-3").unwrap();
    assert!(
        detail.size.width >= px(350.) && detail.right() <= menu.right(),
        "{detail:?} {menu:?}"
    );
    let long = cx.debug_bounds("completion-detail-4").unwrap();
    assert!(long.right() <= menu.right() && long.size.height == detail.size.height);
    cx.simulate_resize(size(px(735.), px(720.)));
    cx.run_until_parked();
    let narrow = cx.debug_bounds("completion-menu").unwrap();
    let editor = cx.update(|_, cx| view.read(cx).reading.bounds[0].get());
    assert!(
        narrow.left() >= editor.left()
            && narrow.right() <= editor.right()
            && narrow.size.width < menu.size.width,
        "{narrow:?} {editor:?}"
    );
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    cx.simulate_keystrokes("down up enter");
    cx.run_until_parked();
    let text = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
    };
    assert!(text(cx).ends_with("print(arg)"), "{:?}", text(cx));
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input(&format!("{}fmt.pr", " ".repeat(65)));
    wait(cx, "completion-menu");
    let menu = cx.debug_bounds("completion-menu").unwrap();
    assert!(
        menu.left() >= page.left() && menu.right() <= page.right(),
        "{menu:?} {page:?}"
    );
    let prefix = text(cx);
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert!(text(cx).ends_with("fmt.Print()"), "{:?}", text(cx));
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), prefix.len() + 4));
    wait(cx, "signature-help");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(cx), prefix);
    cx.simulate_keystrokes("shift-cmd-z");
    assert!(text(cx).ends_with("fmt.Print()"));
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), prefix.len() + 4));
    cx.simulate_keystrokes("cmd-z");
    cx.simulate_input(".");
    wait(cx, "completion-menu");
    let blank = page.bottom_right() - point(px(70.), px(70.));
    cx.simulate_click(blank, Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert!(!view.read(cx).reader.read(cx).completion_visible(cx)));
    cx.simulate_event(ScrollWheelEvent {
        position: blank,
        delta: ScrollDelta::Pixels(point(px(0.), px(-30.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    cx.simulate_keystrokes("cmd-down ctrl-space");
    wait(cx, "completion-menu");
    cx.simulate_keystrokes("down tab");
    cx.run_until_parked();
    assert!(text(cx).ends_with(".private"), "{:?}", text(cx));
    cx.simulate_keystrokes("ctrl-space");
    wait(cx, "completion-menu");
    cx.simulate_keystrokes("escape");
    cx.simulate_input("(");
    wait(cx, "signature-help");
    let active = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let hint = view
                .read(cx)
                .assistance
                .as_ref()
                .unwrap()
                .signature
                .as_ref()
                .unwrap();
            hint.label[hint.active.clone().unwrap()].to_string()
        })
    };
    assert_eq!(active(cx), "a");
    cx.simulate_input(",");
    wait(cx, "signature-help");
    assert_eq!(active(cx), "b");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .assistance
                .as_ref()
                .unwrap()
                .signature
                .is_none()
        )
    });
    cx.simulate_input("(");
    wait(cx, "signature-help");
    cx.simulate_keystrokes("left");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .assistance
                .as_ref()
                .unwrap()
                .signature
                .is_none()
        )
    });
    cx.simulate_input("(");
    wait(cx, "signature-help");
    cx.simulate_input(")");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .assistance
                .as_ref()
                .unwrap()
                .signature
                .is_none()
        )
    });
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("中x📦");
    let before = text(cx);
    cx.simulate_keystrokes("alt-shift-f");
    poll_until(&view, cx, |s| s.toast.is_some());
    assert_eq!(text(cx), format!("// formatted\n{before}"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(cx), before);
    cx.simulate_keystrokes("cmd-s");
    poll_until(&view, cx, |s| !s.tools.modified && !s.busy);
    cx.simulate_keystrokes("ctrl-space");
    wait(cx, "completion-menu");
    cx.simulate_keystrokes("cmd-e");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx).assistance.is_none()
                && !view.read(cx).reader.read(cx).completion_visible(cx)
        )
    });
    cx.simulate_keystrokes("cmd-e ctrl-space");
    wait(cx, "completion-menu");
    let old_client = cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            let client = Arc::downgrade(s.server.as_ref().unwrap());
            s.settings.lsp_enabled = false;
            s.reset_server();
            cx.notify();
            client
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.can_format() && !s.reader.read(cx).completion_visible(cx));
        assert!(s.reader.read(cx).edit_filter.is_some());
    });
    poll_until(&view, cx, |_| old_client.upgrade().is_none());
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.reset_server();
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-space");
    wait(cx, "completion-menu");
    click(cx, "file-1");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    cx.update(|_, cx| {
        assert!(
            view.read(cx).assistance.is_none()
                && !view.read(cx).reader.read(cx).completion_visible(cx)
        )
    });
    poll_until(&view, cx, |_| {
        fs::read_to_string(&log).unwrap().contains("didClose")
    });
    let log = fs::read_to_string(log).unwrap();
    let packets: Vec<serde_json::Value> = log
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let first = packets
        .iter()
        .find(|m| m["method"] == "textDocument/completion")
        .unwrap();
    assert_eq!(first["params"]["position"]["character"], 2, "{log}");
    let change = packets
        .iter()
        .find(|m| m["method"] == "textDocument/didChange")
        .unwrap();
    assert_eq!(
        change["params"]["contentChanges"][0]["range"]["end"],
        serde_json::json!({"line":2,"character":0})
    );
    for method in [
        "didOpen",
        "didChange",
        "didSave",
        "triggerCharacter\": \".",
        "signatureHelp",
        "formatting",
    ] {
        assert!(log.contains(method), "{log}");
    }
    drop(repo);
}

#[gpui::test]
fn bracket_assistance(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(repo.path().join("a.go"), "func look() {").unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-e cmd-down enter");
    let check = |cx: &mut gpui::VisualTestContext, expected: &str| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let reader = view.read(cx).reader.read(cx);
            let mut text = reader.value().to_string();
            text.insert(reader.cursor(), '│');
            assert_eq!(text, expected)
        })
    };
    check(cx, "func look() {\n\t│\n}");
    cx.simulate_keystrokes("cmd-z");
    check(cx, "func look() {│");
    cx.simulate_keystrokes("cmd-a backspace");
    for (open, close) in [("(", ")"), ("[", "]"), ("{", "}")] {
        cx.simulate_input(open);
        check(cx, &format!("{open}│{close}"));
        cx.simulate_keystrokes("enter");
        check(cx, &format!("{open}\n\t│\n{close}"));
        cx.simulate_keystrokes("cmd-z");
        check(cx, &format!("{open}│{close}"));
        cx.simulate_input(close);
        check(cx, &format!("{open}{close}│"));
        cx.simulate_keystrokes("left backspace");
        check(cx, "│");
        cx.simulate_keystrokes("cmd-z");
        check(cx, &format!("{open}│{close}"));
        cx.simulate_keystrokes("shift-cmd-z");
        check(cx, "│");
        cx.simulate_input(open);
        cx.simulate_keystrokes("cmd-z");
        check(cx, "│");
        cx.simulate_keystrokes("shift-cmd-z");
        check(cx, &format!("{open}│{close}"));
        cx.simulate_keystrokes("cmd-a backspace");
    }
    cx.simulate_input("变量(");
    check(cx, "变量(│)");
    cx.simulate_keystrokes("cmd-z shift-cmd-z");
    check(cx, "变量(│)");
    cx.simulate_keystrokes("cmd-a");
    cx.update(|w, cx| {
        view.read(cx).reader.clone().update(cx, |r, cx| {
            r.replace_text_in_range(None, "\tif ok {\n\t}", w, cx)
        })
    });
    cx.simulate_keystrokes("cmd-up cmd-right enter");
    check(cx, "\tif ok {\n\t\t│\n\t}");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("call");
    cx.simulate_keystrokes("cmd-left");
    cx.simulate_input("(");
    check(cx, "(│call");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("// comment {");
    check(cx, "// comment {│");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("\"text (");
    check(cx, "\"text (│");
}

#[gpui::test]
fn unicode_edit_keys_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(repo.path().join("a.go"), "中文🙂").unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-e cmd-down");
    let check = |cx: &mut gpui::VisualTestContext, expected: &str| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let r = view.read(cx).reader.read(cx);
            let mut text = r.value().to_string();
            text.insert(r.cursor(), '│');
            assert_eq!(text, expected);
        })
    };
    cx.simulate_keystrokes("enter");
    check(cx, "中文🙂\n│");
    cx.simulate_keystrokes("cmd-z backspace");
    check(cx, "中文│");
    cx.simulate_keystrokes("cmd-z left enter");
    check(cx, "中文\n│🙂");
    cx.simulate_keystrokes("cmd-z backspace");
    check(cx, "中│🙂");
    cx.simulate_keystrokes("cmd-z cmd-down");
    cx.simulate_input("a中🦀{");
    check(cx, "中文🙂a中🦀{│}");
    cx.simulate_keystrokes("enter");
    check(cx, "中文🙂a中🦀{\n\t│\n}");
    cx.simulate_keystrokes("cmd-z backspace");
    check(cx, "中文🙂a中🦀│");
    cx.simulate_keystrokes("cmd-z");
    check(cx, "中文🙂a中🦀{│}");
}

#[gpui::test]
fn unicode_yaml_format_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    let original = "主题:   😀中a\n    描述:   x中文🚀";
    fs::write(repo.path().join("test.yaml"), original).unwrap();
    click(cx, "refresh");
    poll_until(&view, cx, |s| !s.busy && s.files.len() == 3);
    click(cx, "file-2");
    poll_until(&view, cx, |s| s.content_loaded);
    let value = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let r = view.read(cx).reader.read(cx);
            assert!(r.value().is_char_boundary(r.cursor()));
            r.value().to_string()
        })
    };
    cx.simulate_keystrokes("cmd-e cmd-down alt-shift-f");
    assert_eq!(value(cx), "主题: 😀中a\n  描述: x中文🚀");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(value(cx), original);
    cx.simulate_keystrokes("cmd-down enter");
    assert_eq!(value(cx), format!("{original}\n    "));
    cx.simulate_keystrokes("cmd-z backspace");
    assert!(value(cx).ends_with("x中文"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(value(cx), original);
}

#[gpui::test]
fn unicode_ime_relative_selection(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(repo.path().join("a.go"), "中文🙂").unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-e cmd-down");
    cx.update(|w, cx| {
        view.read(cx).reader.clone().update(cx, |r, cx| {
            for (marked, selected, offset) in [("你🙂", 3, 7), ("键🚀", 2, 3), ("键🚀", 3, 7)]
            {
                r.replace_and_mark_text_in_range(None, marked, Some(selected..selected), w, cx);
                let pos = "中文🙂".len() + offset;
                assert_eq!(r.code_selection(), pos..pos);
            }
            r.unmark_text(w, cx);
        })
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).value().as_ref(),
            "中文🙂键🚀\n"
        )
    });
}

#[gpui::test]
fn unicode_ime_unmark_then_backspace(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let repo = test_repo(&view, cx);
    fs::write(repo.path().join("a.go"), "中文🙂").unwrap();
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("cmd-e cmd-down");
    cx.update(|w, cx| {
        view.read(cx).reader.clone().update(cx, |r, cx| {
            r.replace_and_mark_text_in_range(None, "你🙂", Some(3..3), w, cx);
            r.unmark_text(w, cx);
        })
    });
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).value().as_ref(), "中文🙂你"));
}
