use super::*;
use gpui::EntityInputHandler;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

fn copy_project(source: &Path, target: &Path) {
    for file in fs::read_dir(source).unwrap().flatten() {
        let path = target.join(file.file_name());
        if file.file_type().unwrap().is_dir() {
            fs::create_dir(&path).unwrap();
            copy_project(&file.path(), &path);
        } else {
            fs::copy(file.path(), path).unwrap();
        }
    }
}

#[cfg(unix)]
#[gpui::test]
fn java_annotation_lsp_virtual_source_chain_and_reopen(cx: &mut TestAppContext) {
    use super::{compare::git, navigation_feedback::command_click_at};
    use alula_code::navigation::Origin;
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    let caller = "package app;\nimport lib.*;\n@Traced(\"save\")\n@Audited\nclass Service {}\n";
    fs::write(root.join("Service.java"), caller).unwrap();
    let status = || git(&root, &["status", "--porcelain"]);
    let before = status();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../alula-code/tests/fixtures/java_annotations.py");
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_preload = false;
            s.settings
                .lsp_commands
                .insert("java".into(), format!("python3 '{}'", script.display()));
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    let wait_caller = |cx: &mut gpui::VisualTestContext| {
        poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    };
    let dependency = |cx: &mut gpui::VisualTestContext, name: &str| {
        let file = format!("{name}.java");
        poll_until(&view, cx, |s| {
            if let Some(notice) = &s.reading.notice {
                panic!("{name}: {}", notice.text);
            }
            s.content_loaded
                && s.reading.pending.is_none()
                && s.selected.as_ref().is_some_and(|p| p.ends_with(&file))
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            let id = &s.reading.sources[s.selected.as_ref().unwrap()];
            assert!(matches!(id.origin(), Origin::Virtual(_)));
            assert_eq!(id.project_root(), root);
            assert!(id.git_path().is_none() && !s.can_edit_source());
            let offset =
                s.content.find(&format!("@interface {name}")).unwrap() + "@interface ".len();
            let reader = s.reader.read(cx);
            assert_eq!(reader.cursor(), offset);
            assert_eq!(s.session.offset(), offset);
            let y = px(s
                .viewport
                .row_y(false, reader.cursor_position().line as usize));
            assert!(y >= px(0.) && y < s.reading.bounds[0].get().size.height);
            id.clone()
        })
    };
    wait_caller(cx);
    command_click_at(&view, cx, caller.find("@Traced").unwrap());
    let traced = dependency(cx, "Traced");
    assert!(cx.debug_bounds("lsp-matched").is_some());
    let at = cx.update(|_, cx| view.read(cx).content.find("Audited").unwrap() + 2);
    command_click_at(&view, cx, at);
    let audited = dependency(cx, "Audited");
    assert!(cx.debug_bounds("lsp-matched").is_some());
    let back_to_traced = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, cx, |s| {
            s.content_loaded && s.content.contains("@interface Traced")
        });
    };
    back_to_traced(cx);
    cx.simulate_keystrokes("alt-cmd-right");
    assert_eq!(dependency(cx, "Audited"), audited);
    back_to_traced(cx);
    cx.simulate_keystrokes("alt-cmd-left");
    wait_caller(cx);
    cx.simulate_keystrokes("cmd-b");
    assert_eq!(dependency(cx, "Traced"), traced);
    cx.simulate_keystrokes("cmd-w");
    cx.update(|_, cx| {
        assert!(
            !view
                .read(cx)
                .reading
                .tabs
                .paths()
                .contains(&traced.root().join(traced.path()))
        );
    });
    click(cx, "file-0");
    wait_caller(cx);
    command_click_at(&view, cx, caller.find("Traced").unwrap() + 2);
    assert_eq!(dependency(cx, "Traced"), traced);
    let hit = super::symbol_hover::hit(&view, cx, "value");
    cx.simulate_click(hit, Modifiers::default());
    let clicked = cx.update(|_, cx| {
        let s = view.read(cx);
        let offset = s.reader.read(cx).cursor();
        let start = s.content.find("value").unwrap();
        assert!((start..=start + "value".len()).contains(&offset));
        offset
    });
    cx.simulate_keystrokes("alt-cmd-left");
    assert_eq!(dependency(cx, "Traced"), traced);
    click(cx, "navigate-forward");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.reading.sources[s.selected.as_ref().unwrap()], traced);
        assert_eq!(s.reader.read(cx).cursor(), clicked);
        assert!(!s.can_edit_source());
    });
    assert_eq!(status(), before);
}

#[gpui::test]
fn spring_order_flow(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let root = std::env::var_os("ALULA_SPRING")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let root = temp.path().join("orders");
            fs::create_dir_all(root.join("src")).unwrap();
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/spring-orders");
            copy_project(&fixture.join("src"), &root.join("src"));
            fs::copy(fixture.join("pom.xml"), root.join("pom.xml")).unwrap();
            assert!(
                Command::new("git")
                    .current_dir(&root)
                    .args(["init", "-q"])
                    .status()
                    .unwrap()
                    .success()
            );
            root
        });
    let root = root.canonicalize().unwrap();
    crate::palette::register_languages();
    let (view, cx) = workspace(cx);
    let live = std::env::var("ALULA_SPRING_LSP").ok();
    cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings_store = Some(alula_platform::SettingsStore::new(
                temp.path().join("settings.json"),
            ));
            if let Some(command) = &live {
                s.settings.lsp_enabled = true;
                s.settings.lsp_timeout = 40;
                s.settings
                    .lsp_commands
                    .insert("java".into(), command.clone());
            }
            s.open(root, cx);
        })
    });
    poll_until(&view, cx, |s| {
        s.snapshot.is_some() && s.index_ready && !s.busy
    });
    click(cx, "search-project");
    cx.simulate_input("OrderController.java");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(180));
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.simulate_keystrokes("enter");
    let wait = |cx: &mut gpui::VisualTestContext, file: &str| {
        poll_until(&view, cx, |s| {
            s.content_loaded && s.selected.as_deref().is_some_and(|p| p.ends_with(file))
        });
    };
    wait(cx, "api/OrderController.java");
    let bench = std::env::var_os("ALULA_BENCH_LSP").is_some();
    let sample = |_cx: &mut gpui::VisualTestContext, _stage: &str| {
        #[cfg(target_os = "macos")]
        if bench {
            memory_sample(_stage, std::process::id());
            if let Some(pid) =
                _cx.update(|_, cx| view.read(cx).server.as_ref().and_then(|s| s.process_id()))
            {
                memory_sample(&format!("{_stage}-server"), pid);
            }
        }
    };
    sample(cx, "opened");
    let jump = |cx: &mut gpui::VisualTestContext,
                needle: &str,
                delta: usize,
                alt: bool,
                file: &str,
                dest: &str| {
        eprintln!("jump {needle} to {file}: {dest}");
        let pos = cx.update(|w, cx| {
            let s = view.read(cx);
            let offset = s.content.rfind(needle).unwrap() + delta;
            let col = s.content[..offset].encode_utf16().count();
            let rect = s.reading.bounds[0].get();
            let glyph = s
                .reader
                .clone()
                .update(cx, |r, cx| r.bounds_for_range(col..col, rect, w, cx))
                .unwrap()
                .center();
            let s = view.read(cx);
            let row = s.content[..offset].bytes().filter(|b| *b == b'\n').count();
            point(
                glyph.x,
                rect.top() + px(s.viewport.row_y(false, row) + s.viewport.row_height() * 0.5),
            )
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            let rect = s.reading.bounds[0].get();
            assert!(rect.contains(&pos), "{needle} {rect:?} {pos:?}");
        });
        cx.simulate_click(
            pos,
            Modifiers {
                platform: true,
                alt,
                ..Default::default()
            },
        );
        poll_until(&view, cx, |s| {
            assert!(
                s.reading.notice.is_none(),
                "{needle}: {:?} {:?}",
                s.reading.notice.as_ref().map(|n| &n.text),
                s.selected
            );
            s.content_loaded
                && !s.status.contains("正在分析")
                && s.selected.as_deref().is_some_and(|p| p.ends_with(file))
        });
        cx.update(|_, cx| {
            let s = view.read(cx);
            if live.is_some()
                && matches!(
                    needle,
                    "@ReadOrder" | "service.detail" | "interface OrderService" | "Order detail"
                )
            {
                let msg = s.server.as_ref().unwrap().status();
                eprintln!("{needle} {msg}");
                assert!(msg.contains("上次导航匹配"), "{msg}");
            }
            if live.is_some()
                && matches!(
                    needle,
                    "#findById" | "#markPaid" | "Order findById" | "int paidCount"
                )
            {
                assert!(matches!(
                    s.reading.route,
                    Some(super::super::navigation_feedback::Route::Builtin)
                ));
            }
            let cursor = s.reader.read(cx).cursor();
            assert!(
                s.content[cursor..].starts_with(dest),
                "{file} {cursor} {} {:?}",
                s.status,
                s.content[cursor..].lines().next()
            );
        });
    };
    jump(
        cx,
        "@ReadOrder",
        0,
        false,
        "api/ReadOrder.java",
        "ReadOrder",
    );
    cx.simulate_keystrokes("alt-cmd-left");
    wait(cx, "api/OrderController.java");
    let dependency = |cx: &mut gpui::VisualTestContext, name: &str, from: &str| {
        let file = format!("{}.java", &name[1..]);
        jump(cx, name, 3, false, &file, &name[1..]);
        cx.update(|_, cx| {
            let s = view.read(cx);
            let id = &s.reading.sources[s.selected.as_ref().unwrap()];
            assert!(id.git_path().is_none() && !s.can_edit_source());
            assert!(s.content.contains("@interface"));
            eprintln!("{} {}", id.display(), s.content.len());
        });
        cx.simulate_keystrokes("alt-cmd-left");
        wait(cx, from);
    };
    if live.is_some() {
        sample(cx, "local");
        dependency(cx, "@RestController", "api/OrderController.java");
        sample(cx, "first");
        cx.simulate_keystrokes("alt-cmd-right");
        wait(cx, "RestController.java");
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("interface");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.file_find_visible && s.matches.current_offset().is_some());
        });
        cx.simulate_keystrokes("escape");
        if bench {
            cx.simulate_keystrokes("alt-cmd-left");
            wait(cx, "api/OrderController.java");
            for _ in 0..10 {
                dependency(cx, "@RestController", "api/OrderController.java");
            }
            sample(cx, "repeat");
            cx.simulate_keystrokes("alt-cmd-right");
            wait(cx, "RestController.java");
        }
        dependency(cx, "@Controller", "RestController.java");
        cx.simulate_keystrokes("alt-cmd-left");
        wait(cx, "api/OrderController.java");
        dependency(cx, "@GetMapping", "api/OrderController.java");
    }
    jump(
        cx,
        "service.detail",
        10,
        false,
        "app/OrderService.java",
        "detail",
    );
    jump(
        cx,
        "Order detail",
        8,
        true,
        "app/OrderServiceImpl.java",
        "detail",
    );
    cx.simulate_keystrokes("alt-cmd-left");
    wait(cx, "app/OrderService.java");
    jump(
        cx,
        "interface OrderService",
        14,
        true,
        "app/OrderServiceImpl.java",
        "OrderServiceImpl",
    );
    if live.is_some() {
        dependency(cx, "@Service", "app/OrderServiceImpl.java");
        dependency(cx, "@Transactional", "app/OrderServiceImpl.java");
    }
    jump(
        cx,
        "#markPaid",
        4,
        false,
        "store/OrderMapper.java",
        "markPaid",
    );
    cx.simulate_keystrokes("alt-cmd-left");
    wait(cx, "app/OrderServiceImpl.java");
    jump(
        cx,
        "#findById",
        4,
        false,
        "store/OrderMapper.java",
        "findById",
    );
    jump(
        cx,
        "Order findById",
        9,
        false,
        "mapper/PurchaseQueries.xml",
        "findById",
    );
    jump(
        cx,
        "refid=\"columns",
        10,
        false,
        "mapper/PurchaseQueries.xml",
        "columns",
    );
    jump(
        cx,
        "resultMap=\"orderRow",
        14,
        false,
        "mapper/PurchaseQueries.xml",
        "orderRow",
    );
    jump(
        cx,
        "id=\"findById",
        7,
        false,
        "store/OrderMapper.java",
        "findById",
    );
    if live.is_some() {
        dependency(cx, "@Mapper", "store/OrderMapper.java");
        dependency(cx, "@Select", "store/OrderMapper.java");
    }
    jump(
        cx,
        "int paidCount",
        7,
        true,
        "store/OrderMapper.java",
        "Select",
    );
    sample(cx, "end");
    if live.is_some() && bench {
        dependency(cx, "@Select", "store/OrderMapper.java");
        let server = cx.update(|_, cx| view.read(cx).server.clone().unwrap());
        let tabs = cx.update(|_, cx| view.read(cx).reading.tabs.paths().to_vec());
        let pid = server.process_id().unwrap();
        assert!(!server.release_idle(Duration::from_secs(180)));
        if std::env::var_os("ALULA_BENCH_IDLE").is_some() {
            std::thread::sleep(Duration::from_secs(181));
            cx.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
        } else {
            assert!(server.release_idle(Duration::ZERO));
        }
        std::thread::sleep(Duration::from_millis(500));
        assert!(server.process_id().is_none());
        #[cfg(unix)]
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        sample(cx, "released");
        cx.simulate_keystrokes("alt-cmd-right");
        wait(cx, "Select.java");
        cx.simulate_keystrokes("alt-cmd-left");
        wait(cx, "store/OrderMapper.java");
        dependency(cx, "@Mapper", "store/OrderMapper.java");
        assert_ne!(server.process_id(), Some(pid));
        cx.update(|_, cx| assert_eq!(view.read(cx).reading.tabs.paths(), tabs));
        sample(cx, "restart");
    }
}
