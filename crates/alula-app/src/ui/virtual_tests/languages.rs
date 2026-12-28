use super::*;
use gpui::EntityInputHandler;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[path = "../../../../../tests/support/advanced_lab.rs"]
mod advanced;
#[path = "../../../../../tests/support/language_lab.rs"]
mod lab;

#[gpui::test]
fn open_search_and_jump_in_source_projects(cx: &mut TestAppContext) {
    run_projects(
        cx,
        lab::PROJECTS.iter().map(|p| (p, None)),
        "ALULA_LAB",
        std::env::var_os("ALULA_LAB_SERVERS").is_some(),
    );
}

#[gpui::test]
fn advanced_checkout_events(cx: &mut TestAppContext) {
    run_projects(
        cx,
        advanced::PROJECTS.iter().map(|(p, next)| (p, Some(*next))),
        "ALULA_ADVANCED",
        std::env::var_os("ALULA_ADVANCED_SERVERS").is_some(),
    );
}

fn run_projects(
    cx: &mut TestAppContext,
    projects: impl Iterator<Item = (&'static lab::Project, Option<&'static str>)>,
    directory: &str,
    live: bool,
) {
    crate::palette::register_languages();
    let (view, cx) = workspace(cx);
    let temp = tempfile::tempdir().unwrap();
    let saved = std::env::var_os(directory).map(PathBuf::from);
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings_store = Some(alula_platform::SettingsStore::new(
                temp.path().join("settings.json"),
            ));
            s.settings.lsp_enabled = live;
            for (key, _, _) in alula_code::navigation::lsp::SERVERS {
                if let Ok(v) = std::env::var(format!("ALULA_LSP_{}", key.to_ascii_uppercase())) {
                    s.settings.lsp_commands.insert(key.into(), v);
                }
            }
        })
    });
    for (p, next) in projects {
        if live && std::env::var("ALULA_ONLY").is_ok_and(|v| !v.split(',').any(|l| l == p.language))
        {
            continue;
        }
        let root = saved.as_deref().unwrap_or(temp.path()).join(p.language);
        if saved.is_none() {
            p.write(&root);
        }
        eprintln!("opening {}", root.display());
        let (entry, text) = p.files[0];

        cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.canonicalize().unwrap(), cx)));
        poll_until(&view, cx, |s| {
            s.snapshot.is_some() && !s.busy && s.index_ready
        });
        click(cx, "expand-all");
        cx.run_until_parked();
        let row = cx.update(|_, cx| {
            view.read(cx)
                .tree
                .iter()
                .position(|f| f.path == Path::new(entry))
                .unwrap()
        });
        let selectors = [
            "file-0", "file-1", "file-2", "file-3", "file-4", "file-5", "file-6", "file-7",
            "file-8", "file-9", "file-10", "file-11", "file-12", "file-13", "file-14", "file-15",
            "file-16", "file-17", "file-18", "file-19",
        ];
        click(cx, selectors[row]);
        poll_until(&view, cx, |s| s.content_loaded && s.content == text);
        if live && p.language == "go" {
            for (call, dest) in [("fmt.Println", "Println"), ("return Fprintln(", "Fprintln")] {
                let pos = cx.update(|w, cx| {
                    let s = view.read(cx);
                    let at = s.content.find(call).unwrap() + call.find(dest).unwrap() + 2;
                    let i = s.content[..at].encode_utf16().count();
                    let row = s.content[..at].bytes().filter(|b| *b == b'\n').count();
                    let rect = s.reading.bounds[0].get();
                    let y = rect.top()
                        + px(s.viewport.row_y(false, row) + s.viewport.row_height() * 0.5);
                    let x = s
                        .reader
                        .clone()
                        .update(cx, |r, cx| r.bounds_for_range(i..i, rect, w, cx))
                        .unwrap()
                        .center()
                        .x;
                    assert!(rect.contains(&point(x, y)));
                    point(x, y)
                });
                cx.simulate_click(
                    pos,
                    Modifiers {
                        platform: true,
                        ..Default::default()
                    },
                );
                poll_until(&view, cx, |s| {
                    s.content_loaded
                        && s.selected
                            .as_deref()
                            .is_some_and(|p| p.ends_with("fmt/print.go"))
                        && !s.status.contains("正在分析")
                });
                poll_until(&view, cx, |s| {
                    s.reading.pending.is_none()
                        && s.session.offset()
                            == s.content.find(&format!("func {dest}(")).unwrap() + 5
                });
                cx.update(|_, cx| {
                    let s = view.read(cx);
                    let msg = s.server.as_ref().unwrap().status();
                    assert!(msg.contains("上次导航匹配"), "{msg}");
                    assert!(!s.can_edit_source());
                    assert_eq!(s.reader.read(cx).cursor(), s.session.offset());
                    eprintln!("gopls {dest} {msg}");
                });
                assert!(cx.debug_bounds("lsp-matched").is_some());
            }
            cx.simulate_keystrokes("alt-cmd-left");
            cx.run_until_parked();
            cx.simulate_keystrokes("alt-cmd-left");
            poll_until(&view, cx, |s| s.content_loaded && s.content == text);
        }
        let click_call = |cx: &mut gpui::VisualTestContext, text: &str, call: &str, alt: bool| {
            let pos = cx.update(|w, cx| {
                let s = view.read(cx);
                assert_eq!(
                    super::super::language(s.selected.as_deref().unwrap()),
                    p.language
                );
                let rect = s.reading.bounds[0].get();
                let i = text[..text.rfind(call).unwrap()].encode_utf16().count() + 2;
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
                    alt,
                    ..Default::default()
                },
            );
        };
        if next.is_none() {
            let (call, dest, body, offset) = p.implementation_call();
            click_call(cx, text, call, true);
            poll_until(&view, cx, |s| {
                s.content_loaded
                    && s.selected.as_deref() == Some(Path::new(dest))
                    && s.session.offset() == offset
                    && s.reading.pending.is_none()
            });
            cx.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(s.content, body);
                assert_eq!(s.reader.read(cx).cursor(), offset);
                eprintln!(
                    "{entry} implementation {call} -> {dest} {:?}",
                    s.server.as_ref().map(|c| c.status())
                );
            });
            if live && p.language != "c" {
                assert!(cx.debug_bounds("lsp-matched").is_some());
            }
            cx.simulate_keystrokes("alt-cmd-left");
            poll_until(&view, cx, |s| {
                s.content_loaded && s.content == text && s.reading.pending.is_none()
            });
        }
        let hops = std::iter::once((p.call, p.definition)).chain(next.map(|name| (name, name)));
        for (n, (call, definition)) in hops.enumerate() {
            let (file, text) = p.files[n];
            let (dest, body) = p.files[n + 1];
            click_call(cx, text, call, false);
            poll_until(&view, cx, |s| {
                s.content_loaded && s.selected.as_deref() == Some(Path::new(dest))
            });
            if live {
                assert!(cx.debug_bounds("lsp-matched").is_some());
            }
            cx.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(s.content, body);
                assert!(
                    body[s.reader.read(cx).cursor()..].starts_with(definition),
                    "{file}: {}",
                    s.reader.read(cx).cursor()
                );
                if live {
                    let status = s.server.as_ref().unwrap().status();
                    assert!(status.contains("上次导航匹配"), "{entry}: {status}");
                }
            });
        }
        #[cfg(target_os = "macos")]
        if live && std::env::var_os("ALULA_BENCH_LSP").is_some() {
            memory_sample(p.language, std::process::id());
            let pid =
                cx.update(|_, cx| view.read(cx).server.as_ref().unwrap().process_id().unwrap());
            memory_sample(&format!("{}-server", p.language), pid);
        }
        if next.is_some() {
            for (keys, step) in [("alt-cmd-left", 1), ("alt-cmd-right", 2)] {
                cx.simulate_keystrokes(keys);
                let (file, text) = p.files[step];
                poll_until(&view, cx, |s| {
                    s.content_loaded
                        && s.selected.as_deref() == Some(Path::new(file))
                        && s.content == text
                });
            }
        }
        click(cx, "search-project");
        cx.simulate_input(p.call);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(180));
        poll_until(&view, cx, |s| {
            s.reading.preview.is_some() && s.search_hits.iter().any(|h| h.path == Path::new(entry))
        });
        assert!(cx.debug_bounds("result-title-0").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}

#[gpui::test]
fn composer_dependency_preload_jump_and_back(cx: &mut TestAppContext) {
    if std::env::var_os("ALULA_LAB_SERVERS").is_none() {
        return;
    }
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
    let entry =
        "<?php\nclass Child extends ParentClass {\n    function run(){ $this->sortRows(); }\n}";
    let parent =
        "<?php\nclass ParentClass {\n    /** Sort */\n    public function sortRows() {}\n}";
    let dep = root.join("vendor/demo/lib");
    let dest = dep.join("src/ParentClass.php");
    std::fs::create_dir_all(dep.join("src")).unwrap();
    std::fs::write(dep.join("composer.json"), r#"{"name":"demo/lib"}"#).unwrap();
    std::fs::write(&dest, parent).unwrap();
    std::fs::write(root.join(".git/info/exclude"), "vendor/\n").unwrap();
    std::fs::write(root.join("Child.php"), entry).unwrap();
    let status = || {
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["status", "--porcelain"])
            .output()
            .unwrap()
            .stdout
    };
    let before = status();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.open(root.clone(), cx)
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == entry);
    cx.executor().advance_clock(Duration::from_millis(500));
    poll_until(&view, cx, |s| {
        s.server.as_ref().unwrap().process_id().is_some()
    });
    let pid = cx.update(|_, cx| view.read(cx).server.as_ref().unwrap().process_id());
    let pos = cx.update(|w, cx| {
        let s = view.read(cx);
        let i = entry.find("sortRows").unwrap() + 2;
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
        s.content_loaded && s.selected.as_ref() == Some(&dest)
    });
    assert!(cx.debug_bounds("lsp-matched").is_some());
    cx.simulate_keystrokes("cmd-e");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.can_edit_source() && !s.tools.editing);
        assert_eq!(s.reading.sources[&dest].git_path(), None);
        assert_eq!(s.content, parent);
        assert_eq!(s.reader.read(cx).cursor(), parent.find("sortRows").unwrap());
        assert_eq!(s.server.as_ref().unwrap().process_id(), pid);
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| s.content_loaded && s.content == entry);
    assert_eq!(status(), before);
}
