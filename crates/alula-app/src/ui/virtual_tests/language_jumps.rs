use super::*;

#[gpui::test]
fn go_markers_only_for_complete_contracts(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let tmp = test_repo(&view, win);
    let code = "package demo\ntype Sink struct{}\nfunc (s Sink) Write(p string) error { return nil }\nfunc (s Sink) Flush() {}\nfunc (s Sink) Extra() {}\n";
    let api = "package demo\ntype Writer interface {\n Write(p string) error\n Flush()\n}\ntype Other interface { Extra(value int) }\ntype Partial interface { Extra(); Missing() }\n";
    std::fs::write(tmp.path().join("a.go"), code).unwrap();
    std::fs::write(tmp.path().join("b.go"), api).unwrap();
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.drawers.go_jump(2).is_some()
    });
    let gutter = win.debug_bounds("source-gutter").unwrap();
    let pos = win.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.drawers.go_jump(4).is_none(),
            "a name match is insufficient"
        );
        point(
            gutter.right() - px(8.),
            gutter.top() + px(s.viewport.row_y(false, 2) + 6.),
        )
    });
    win.simulate_mouse_move(pos, None, Modifiers::default());
    win.executor()
        .advance_clock(std::time::Duration::from_millis(850));
    win.run_until_parked();
    win.update(|w, _| assert!(w.has_visible_tooltip()));
    win.simulate_click(pos, Modifiers::default());
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == api && s.drawers.go_jump(2).is_some()
    });
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(!w.has_visible_tooltip());
        assert_eq!(s.session.offset(), api.find("Write(").unwrap());
        assert!(s.drawers.go_jump(5).is_none());
        assert!(s.drawers.go_jump(6).is_none());
    });
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content == code && s.drawers.go_jump(3).is_some()
    });
    win.update(|_, cx| assert_eq!(view.read(cx).session.offset(), code.find("Write(").unwrap()));
}

#[gpui::test]
fn go_command_click_finds_interface_calls_from_both_method_declarations(cx: &mut TestAppContext) {
    use super::compare::{git, repository};
    use gpui::EntityInputHandler;
    let (view, win) = workspace(cx);
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let contract =
        "package api\ntype Item struct{}\ntype Store interface {\n Save(Item) error\n Close()\n}\n";
    let body = "package disk\nimport model \"sample/api\"\nfunc (d *Disk) Save(item model.Item) error { return nil }\n";
    let caller = "package app\nimport a \"sample/api\"\ntype Service struct{ store a.Store }\nfunc (s *Service) Run() { s.store.Save(a.Item{}) }\n";
    let paths = [
        ("go.mod", "module sample\ngo 1.22\n"),
        ("api/types.go", contract),
        ("disk/write.go", body),
        (
            "disk/open.go",
            "package disk\ntype Disk struct{}\nfunc (*Disk) Close() {}\n",
        ),
        ("app/run.go", caller),
    ];
    for (path, text) in paths {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    let status = git(&root, &["status", "--porcelain"]);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = false;
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    for (path, text) in [("api/types.go", contract), ("disk/write.go", body)] {
        win.update(|w, cx| view.update(cx, |s, cx| s.open_paths(&[root.join(path)], w, cx)));
        poll_until(&view, win, |s| s.content_loaded && s.content == text);
        let at = text.find("Save").unwrap() + 1;
        let hit = win.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let row = text[..at].matches('\n').count();
            let y = rect.top() + px(s.viewport.row_y(false, row) + 6.);
            let x = s.reader.clone().update(cx, |r, cx| {
                r.bounds_for_range(at..at, rect, w, cx).unwrap().left()
            });
            point(x, y)
        });
        win.simulate_click(
            hit,
            Modifiers {
                platform: true,
                ..Default::default()
            },
        );
        poll_until(&view, win, |s| {
            if let Some(notice) = &s.reading.notice {
                panic!("{path}: {}", notice.text);
            }
            s.content_loaded && s.content == caller
        });
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(
                s.selected.as_deref(),
                Some(std::path::Path::new("app/run.go"))
            );
            assert_eq!(s.session.offset(), caller.find("Save").unwrap());
        });
        win.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, win, |s| s.content_loaded && s.content == text);
    }
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    for (path, text) in paths {
        assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), text);
    }
}

#[gpui::test]
fn header_implementation_click_and_back_use_verified_source_positions(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (view, win) = workspace(cx);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let header = "int convert(int count);\n";
    let body = "#include \"api.h\"\nint convert(int n) { return n; }\n";
    for (path, text) in [("include/api.h", header), ("src/worker.c", body)] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "expand-all");
    click(win, "file-1");
    poll_until(&view, win, |s| s.content_loaded && s.content == header);
    let hit = win.update(|w, cx| {
        let s = view.read(cx);
        let rect = s.reading.bounds[0].get();
        let y = rect.top() + px(s.viewport.row_y(false, 0) + 6.);
        let x = s.reader.clone().update(cx, |r, cx| {
            r.bounds_for_range(6..6, rect, w, cx).unwrap().left()
        });
        point(x, y)
    });
    win.simulate_click(
        hit,
        Modifiers {
            alt: true,
            platform: true,
            ..Default::default()
        },
    );
    for i in 0..2 {
        if i > 0 {
            win.simulate_keystrokes("alt-cmd-b");
        }
        poll_until(&view, win, |s| s.content_loaded && s.content == body);
        win.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.session.offset(), body.find("convert").unwrap());
            assert_eq!(
                s.selected.as_deref(),
                Some(std::path::Path::new("src/worker.c"))
            );
        });
        win.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, win, |s| s.content_loaded && s.content == header);
    }
}

#[gpui::test]
fn generic_and_reexported_calls_keep_correct_files_through_back_and_forward(
    cx: &mut TestAppContext,
) {
    use gpui::EntityInputHandler;
    let (view, win) = workspace(cx);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let java = "package sample;\nclass Caller {\n String read(Codec<String> c) { return c.decode(3); }\n}\n";
    let js = "import { Archive, LIMIT } from './index';\nexport function read(a: Archive) { return a.fetch(3) ?? LIMIT; }\n";
    let model = "export const LIMIT = 7;\nexport interface Archive { fetch(n: number): number; }\nexport class Local implements Archive { fetch(n: number) { return n; } }\n";
    let concrete = "package sample;\nclass TextCodec extends GenericCodec<String> {\n public String decode(int n) { return null; }\n}\n";
    for (p, code) in [
        ("Caller.java", java),
        ("Caller.ts", js),
        (
            "Codec.java",
            "package sample;\ninterface Codec<T> { T decode(int n); }\n",
        ),
        (
            "GenericCodec.java",
            "package sample;\nabstract class GenericCodec<T> implements Codec<T> {}\n",
        ),
        ("TextCodec.java", concrete),
        ("index.ts", "export * from './records';\n"),
        ("records.ts", model),
    ] {
        std::fs::write(root.join(p), code).unwrap();
    }
    win.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, win, |s| {
        s.snapshot.is_some() && !s.busy && s.files.len() == 7
    });
    for (file, source, needle, implementation, body, destination) in [
        (
            "file-0",
            java,
            "decode",
            true,
            concrete,
            concrete.find("decode").unwrap(),
        ),
        (
            "file-1",
            js,
            "LIMIT",
            false,
            model,
            model.find("LIMIT").unwrap(),
        ),
        (
            "file-1",
            js,
            "fetch",
            true,
            model,
            model.rfind("fetch").unwrap(),
        ),
    ] {
        click(win, file);
        poll_until(&view, win, |s| s.content_loaded && s.content == source);
        let at = source.rfind(needle).unwrap() + 1;
        let hit = win.update(|w, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            let row = source[..at].matches('\n').count();
            let y = rect.top() + px(s.viewport.row_y(false, row) + 6.);
            let x = s.reader.clone().update(cx, |i, cx| {
                i.bounds_for_range(at..at, rect, w, cx).unwrap().left()
            });
            point(x, y)
        });
        win.simulate_click(
            hit,
            Modifiers {
                alt: implementation,
                platform: true,
                ..Default::default()
            },
        );
        for pass in 0..2 {
            if pass == 1 {
                win.simulate_keystrokes("alt-cmd-right");
            }
            poll_until(&view, win, |s| s.content_loaded && s.content == body);
            win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), destination));
            win.simulate_keystrokes("alt-cmd-left");
            poll_until(&view, win, |s| s.content_loaded && s.content == source);
            win.update(|_, cx| assert!(view.read(cx).reader.read(cx).cursor().abs_diff(at) <= 1));
        }
    }
}
