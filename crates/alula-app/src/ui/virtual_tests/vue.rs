//! Vue source, preview and merge editor event coverage on the GPUI test platform.
use super::*;
use super::{constant_references::check_token, navigation_feedback::command_click_at};
use gpui::EntityInputHandler;
use std::{fs, time::Duration};

#[cfg(unix)]
#[path = "../../../../../tests/support/vue_server.rs"]
mod vue_server;

#[cfg(unix)]
fn preview_page(view: &gpui::Entity<Workspace>, win: &mut gpui::VisualTestContext) {
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("page.vue");
    win.executor().advance_clock(Duration::from_millis(200));
    poll_until(view, win, |s| s.reading.preview.is_some());
}

#[cfg(unix)]
fn preview_jump(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    page: &str,
    at: usize,
) {
    let point = win.update(|w, cx| {
        let s = view.read(cx);
        let pos = page[..at].encode_utf16().count();
        let bounds = s.reading.bounds[1].get();
        s.preview
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(pos..pos, bounds, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    win.simulate_click(
        point,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
}

#[cfg(unix)]
#[gpui::test]
fn vue_shared_instance_method_uses_the_initialized_object_in_both_readers(cx: &mut TestAppContext) {
    use vue_server::*;
    let tools = tempfile::tempdir().unwrap();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let cmd = install(root, tools.path());
    service(root);
    let page = format!("<script>\n{USE_SERVICE}</script>");
    fs::write(root.join("page.vue"), &page).unwrap();
    fs::write(root.join(".git/info/exclude"), "node_modules/\n").unwrap();
    let git = compare::git(root, &["status", "--porcelain"]);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_commands.insert("vue".into(), cmd);
            s.settings.lsp_languages = Some(["vue".into()].into());
            s.reset_server();
        })
    });
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    for (needle, body, definition) in [
        ("readClient()", SERVICE, "current()"),
        ("publish(", CLIENT, "publish:"),
    ] {
        command_click_at(&view, win, page.find(needle).unwrap() + 1);
        poll_until(&view, win, |s| {
            s.content_loaded
                && s.content == body
                && s.session.offset() == body.find(definition).unwrap()
        });
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(
                s.reading.sources[s.selected.as_ref().unwrap()]
                    .git_path()
                    .is_none()
            );
        });
        win.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, win, |s| s.content_loaded && s.content == page);
    }
    win.simulate_keystrokes("cmd-b");
    poll_until(&view, win, |s| s.content_loaded && s.content == CLIENT);
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    preview_page(&view, win);
    preview_jump(&view, win, &page, page.find("publish(").unwrap() + 1);
    poll_until(&view, win, |s| {
        s.reading.preview.as_ref().is_some_and(|t| {
            t.verify(CLIENT) && t.position.offset(CLIENT) == CLIENT.find("publish:")
        })
    });
    let at = symbol_hover::hit(&view, win, "build");
    win.simulate_click(at, Modifiers::default());
    let clicked = win.update(|_, cx| view.read(cx).preview.read(cx).cursor());
    let start = CLIENT.find("build").unwrap();
    assert!((start..start + "build".len()).contains(&clicked));
    let travel = |win: &mut gpui::VisualTestContext, key: &str, text: &str| {
        win.simulate_keystrokes(key);
        poll_until(&view, win, |s| s.lookup.pending_preview.is_none());
        win.update(|_, cx| {
            let s = view.read(cx);
            let target = s.reading.preview.as_ref().unwrap();
            assert!(target.verify(text));
            assert_eq!(target.source.git_path().is_none(), text == CLIENT);
            let offset = s.preview.read(cx).cursor();
            assert_eq!(target.position.offset(text), Some(offset));
            assert_eq!(s.content, page);
            offset
        })
    };
    let definition = CLIENT.find("publish:").unwrap();
    assert_eq!(travel(win, "alt-cmd-left", CLIENT), definition);
    travel(win, "alt-cmd-left", &page);
    assert_eq!(travel(win, "alt-cmd-right", CLIENT), definition);
    assert_eq!(travel(win, "alt-cmd-right", CLIENT), clicked);
    win.simulate_keystrokes("escape");
    assert_eq!(compare::git(root, &["status", "--porcelain"]), git);
}

#[cfg(unix)]
#[gpui::test]
fn vue_missing_factory_and_sdk_constructor_keep_the_right_document(cx: &mut TestAppContext) {
    use vue_server::*;
    let tools = tempfile::tempdir().unwrap();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let cmd = install(root, tools.path());
    install_sdk(tools.path());
    let page = format!("<script>\n{FACTORY}\n</script>");
    fs::write(
        root.join(".git/info/exclude"),
        "node_modules/\npackage.json\n",
    )
    .unwrap();
    fs::write(root.join("package.json"), MANIFEST).unwrap();
    fs::write(root.join("page.vue"), &page).unwrap();
    let git = compare::git(root, &["status", "--porcelain"]);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_enabled = true;
            s.settings.lsp_commands.insert("vue".into(), cmd);
            s.settings
                .sdk_roots
                .insert("node".into(), tools.path().into());
            s.reset_server();
        })
    });
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    command_click_at(&view, win, page.find("markStep").unwrap() + 1);
    poll_until(&view, win, |s| s.reading.notice.is_some());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.content, page);
        let msg = &s.reading.notice.as_ref().unwrap().text;
        assert!(msg.contains("@demo/observer"), "{msg}");
    });
    assert!(win.debug_bounds("lsp-missing-module").is_some());
    win.simulate_keystrokes("escape");
    command_click_at(&view, win, page.find("Promise").unwrap() + 1);
    poll_until(&view, win, |s| {
        s.content_loaded
            && s.content == SDK_TEXT
            && s.session.offset() == SDK_TEXT.find("new ").unwrap()
    });
    assert!(win.debug_bounds("lsp-matched").is_some());
    win.simulate_keystrokes("cmd-e");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.tools.editing && s.reading.notice.is_none());
        let path = s.selected.as_ref().unwrap();
        assert_eq!(path, &tools.path().canonicalize().unwrap().join(SDK_FILE));
        assert!(s.reading.sources[path].git_path().is_none());
    });
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    win.simulate_keystrokes("cmd-b");
    poll_until(&view, win, |s| s.content_loaded && s.content == SDK_TEXT);
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    preview_page(&view, win);
    preview_jump(&view, win, &page, page.find("markStep").unwrap() + 1);
    poll_until(&view, win, |s| {
        s.reading
            .notice
            .as_ref()
            .is_some_and(|n| n.text.contains("@demo/observer"))
    });
    assert!(win.debug_bounds("navigation-miss").is_some());
    preview_jump(&view, win, &page, page.find("Promise").unwrap() + 1);
    poll_until(&view, win, |s| {
        s.reading.preview.as_ref().is_some_and(|t| {
            t.source.git_path().is_none()
                && t.verify(SDK_TEXT)
                && t.position.offset(SDK_TEXT) == SDK_TEXT.find("new ")
        })
    });
    win.simulate_keystrokes("escape");
    win.update(|_, cx| assert_eq!(view.read(cx).content, page));
    assert_eq!(compare::git(root, &["status", "--porcelain"]), git);
}

#[cfg(unix)]
#[gpui::test]
fn vue_lsp_only_dependencies_are_read_only_in_reader_and_preview(cx: &mut TestAppContext) {
    use vue_server::*;
    let tools = tempfile::tempdir().unwrap();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let cmd = install(root, tools.path());
    fs::write(root.join(".git/info/exclude"), "node_modules/\n").unwrap();
    let git = compare::git(root, &["status", "--porcelain"]);
    win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.lsp_commands.insert("vue".into(), cmd.clone());
            s.settings.lsp_commands.insert("go".into(), cmd);
        })
    });
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    click(win, "lsp-languages-none");
    click(win, "lsp-language-vue");
    click(win, "lsp-enabled");
    win.simulate_keystrokes("escape");
    click(win, "file-0");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("package demo")
    });
    win.executor().advance_clock(Duration::from_millis(400));
    win.run_until_parked();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == OPTIONS);
    win.executor().advance_clock(Duration::from_millis(400));
    command_click_at(&view, win, OPTIONS.find("local();").unwrap() + 1);
    poll_until(&view, win, |s| {
        s.session.offset() == OPTIONS.rfind("local").unwrap()
    });
    assert!(!tools.path().join("events").exists());
    let at = OPTIONS.rfind("track").unwrap() + 1;
    command_click_at(&view, win, at);
    let dependency = |win: &mut gpui::VisualTestContext| {
        poll_until(&view, win, |s| {
            s.content_loaded
                && s.content == BODY
                && s.session.offset() == BODY.find("track").unwrap()
        });
        win.update(|_, cx| {
            let s = view.read(cx);
            let path = s.selected.as_ref().unwrap();
            assert_eq!(path, &root.canonicalize().unwrap().join(FILE));
            let source = &s.reading.sources[path];
            assert!(source.git_path().is_none());
            assert!(source.display().contains("@demo/metrics@2.1.0"));
        });
    };
    dependency(win);
    assert!(win.debug_bounds("lsp-matched").is_some());
    win.simulate_keystrokes("cmd-e");
    win.update(|_, cx| assert!(!view.read(cx).tools.editing));
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == OPTIONS);
    win.simulate_keystrokes("cmd-b");
    dependency(win);
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == OPTIONS);
    preview_page(&view, win);
    preview_jump(&view, win, OPTIONS, at);
    poll_until(&view, win, |s| {
        s.reading.preview.as_ref().is_some_and(|t| {
            t.source.git_path().is_none()
                && t.verify(BODY)
                && t.position.offset(BODY) == BODY.find("track")
        })
    });
    win.simulate_keystrokes("escape");
    assert_eq!(
        fs::read_to_string(tools.path().join("events"))
            .unwrap()
            .matches("start\n")
            .count(),
        1
    );
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-languages");
    click(win, "lsp-language-vue");
    win.simulate_keystrokes("escape");
    command_click_at(&view, win, at);
    poll_until(&view, win, |s| {
        s.content == OPTIONS && s.session.offset() == OPTIONS.find("track").unwrap()
    });
    win.update(|_, cx| {
        assert!(
            view.read(cx)
                .server
                .as_ref()
                .unwrap()
                .process_id()
                .is_none()
        )
    });
    assert_eq!(compare::git(root, &["status", "--porcelain"]), git);
}

#[gpui::test]
fn vue_offline_reader_and_preview_use_the_same_colored_source_and_history(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let page = format!(
        "<template>中文\n  <user-card @click=\"saveItem\" :name=\"title\" />\n  {{{{ title }}}}\n</template>\n<script setup lang=\"ts\">\nimport UserCard from './user.vue'\nconst title: string = 'ok'\nfunction saveItem() {{ return title }}\n</script>\n<style scoped>.card {{ color: red }}</style>\n{}",
        "\n".repeat(90)
    );
    let child = "<template><button @click=\"resetAll\">{{ name }}</button></template>\n<script>\nexport default { props: ['name'], methods: { resetAll() { return this.name } } }\n</script>";
    fs::write(root.join("page.vue"), &page).unwrap();
    fs::write(root.join("user.vue"), child).unwrap();
    let status = compare::git(root, &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 4);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    let styles = |win: &mut gpui::VisualTestContext, preview: bool| {
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(!s.settings.lsp_enabled && s.server.is_none());
            let input = if preview { &s.preview } else { &s.reader }.read(cx);
            let theme = &cx.theme().highlight_theme;
            for (name, kind) in [
                ("user-card", "tag"),
                ("@click", "attribute"),
                ("saveItem", "variable"),
                ("const", "keyword"),
                ("'ok'", "string"),
                ("color:", "property"),
            ] {
                let at = page.find(name).unwrap();
                let start = page[..at].rfind('\n').map_or(0, |v| v + 1);
                let end = at + page[at..].find('\n').unwrap();
                let color = input
                    .code_styles(&(start..end), theme)
                    .into_iter()
                    .find(|(r, _)| r.contains(&at))
                    .and_then(|(_, s)| s.color);
                assert_eq!(
                    color,
                    theme.style(kind).unwrap().color,
                    "{name} preview={preview}"
                );
            }
        });
    };
    styles(win, false);
    let expect = |win: &mut gpui::VisualTestContext, text: &str, pos| {
        poll_until(&view, win, |s| {
            assert!(
                s.reading.notice.is_none() && s.reading.candidates.is_none(),
                "{} {:?}",
                s.status,
                s.reading.notice.as_ref().map(|n| &n.text)
            );
            s.content_loaded
                && s.content == text
                && s.session.offset() == pos
                && s.reading.pending.is_none()
        });
        win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), pos));
    };
    let rect = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
    win.simulate_click(rect.origin + point(px(500.), px(15.)), Modifiers::default());
    for delta in [-95., 150.] {
        win.simulate_event(ScrollWheelEvent {
            position: rect.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
    }
    command_click_at(&view, win, page.find("saveItem").unwrap() + 2);
    expect(win, &page, page.rfind("saveItem").unwrap());
    win.simulate_keystrokes("alt-f7");
    expect(win, &page, page.find("saveItem").unwrap());
    win.simulate_keystrokes("cmd-b");
    expect(win, &page, page.rfind("saveItem").unwrap());
    command_click_at(&view, win, page.find("card @").unwrap() + 2);
    expect(win, child, 0);
    command_click_at(&view, win, child.find("resetAll").unwrap() + 2);
    expect(win, child, child.rfind("resetAll").unwrap());
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| {
        s.content == child && s.session.offset() < child.find("</template>").unwrap()
    });
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    win.simulate_keystrokes("shift-cmd-f");
    win.simulate_input("page.vue");
    win.executor().advance_clock(Duration::from_millis(200));
    poll_until(&view, win, |s| s.reading.preview.is_some());
    styles(win, true);
    let hit = win.update(|w, cx| {
        let s = view.read(cx);
        let at = page[..page.find("user-card").unwrap()]
            .encode_utf16()
            .count()
            + 2;
        let bounds = s.reading.bounds[1].get();
        s.preview
            .clone()
            .update(cx, |r, cx| r.bounds_for_range(at..at, bounds, w, cx))
            .unwrap()
            .center()
            + point(px(0.), px(8.))
    });
    win.simulate_click(
        hit,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    poll_until(&view, win, |s| {
        s.reading
            .preview
            .as_ref()
            .is_some_and(|t| t.source.path().ends_with("user.vue"))
    });
    win.simulate_keystrokes("escape");
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    styles(win, false);
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn vue_script_and_style_tokens_follow_edits_undo_and_switches(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let text = "<template>你好{{ caption }}</template>\n<script setup>const caption = 'hello'</script>\n<style>.x { width: 10px }</style>\n";
    fs::write(repo.path().join("label.vue"), text).unwrap();
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == text);
    check_token(&view, win, "const", "keyword", false);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(
        &text
            .replace("const caption", "let title")
            .replace("width", "height"),
    );
    win.executor().advance_clock(Duration::from_millis(220));
    check_token(&view, win, "let", "keyword", false);
    check_token(&view, win, "height", "property", false);
    win.simulate_keystrokes("cmd-z");
    win.executor().advance_clock(Duration::from_millis(220));
    check_token(&view, win, "const", "keyword", false);
    click(win, "file-1");
    poll_until(&view, win, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    check_token(&view, win, "func", "keyword", false);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == text);
    check_token(&view, win, "width", "property", false);
    assert_eq!(
        fs::read_to_string(repo.path().join("label.vue")).unwrap(),
        text
    );
}

#[gpui::test]
fn vue_merge_colors_each_snapshot_and_the_accepted_result(cx: &mut TestAppContext) {
    crate::palette::register_languages();
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let left = "<script setup>const name = 'left'</script>\n";
    let right = "<script lang='ts' setup>const count: number = 2</script>\n";
    let text = format!("<<<<<<< HEAD\n{left}=======\n{right}>>>>>>> other\n");
    fs::write(repo.path().join("item.vue"), &text).unwrap();
    let status = compare::git(repo.path(), &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 3);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == text);
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.start_merge(
                alula_core::ConflictVersions {
                    base: None,
                    ours: Some(left.as_bytes().to_vec()),
                    theirs: Some(right.as_bytes().to_vec()),
                },
                w,
                cx,
            )
        })
    });
    win.run_until_parked();
    click(win, "merge-file-ours");
    win.executor().advance_clock(Duration::from_millis(220));
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        let theme = &cx.theme().highlight_theme;
        for (pane, input, body) in [
            ("left", &s.source_left, left),
            ("right", &s.source_right, right),
            ("result", &s.editor, left),
        ] {
            let input = input.read(cx);
            assert_eq!(input.value().as_ref(), body);
            let at = body.find("const").unwrap();
            let styles = input.code_styles(&(0..body.len()), theme);
            assert_eq!(
                styles
                    .iter()
                    .find(|(r, _)| r.contains(&at))
                    .and_then(|(_, s)| s.color),
                theme.style("keyword").unwrap().color,
                "{pane}: {body} {styles:?}"
            );
        }
    });
    assert_eq!(
        compare::git(repo.path(), &["status", "--porcelain"]),
        status
    );
}

#[gpui::test]
fn vue_plugin_jump_and_back_resolve_calls_inside_callbacks_without_lsp(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let page = "<template>中文🙂</template>\n<script>\nexport default { methods: {\n  run() { return new Promise(done => {\n    this.$overlay.dismiss()\n    this.$pick({ done })\n  }) }\n} }\n</script>";
    let plugin = "const tools = { dismiss() {} }\nVue.prototype.$overlay = tools\nVue.prototype.$pick = function (opts) {}";
    fs::write(root.join("page.vue"), page).unwrap();
    fs::write(root.join("plugin.js"), plugin).unwrap();
    let status = compare::git(root, &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 4);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    for needle in ["$pick", "dismiss", "$overlay", "$pick"] {
        let offset = page.find(needle).unwrap() + 2;
        command_click_at(&view, win, offset);
        poll_until(&view, win, |s| {
            assert!(!s.settings.lsp_enabled && s.server.is_none());
            assert!(
                s.reading.notice.is_none() && s.reading.candidates.is_none(),
                "{} {:?}",
                s.status,
                s.reading.notice.as_ref().map(|n| &n.text)
            );
            s.content_loaded
                && s.content == plugin
                && s.session.offset() == plugin.find(needle).unwrap()
        });
        win.simulate_keystrokes("alt-cmd-left");
        poll_until(&view, win, |s| {
            s.content_loaded && s.content == page && s.session.offset().abs_diff(offset) <= 2
        });
    }
    win.simulate_keystrokes("cmd-b");
    poll_until(&view, win, |s| {
        s.content_loaded
            && s.content == plugin
            && s.session.offset() == plugin.find("$pick").unwrap()
    });
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == page);
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn vue_event_and_vuex_jumps_cross_files_and_restore_the_caller(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let child = "<template><button @click=\"submit\">新增</button></template>\n<script>\nexport default { methods: {\n  submit() { this.$emit('addItem') }\n} }\n</script>";
    let page = "<template><entry-row @add-item=\"addLine\" /></template>\n<script>\nimport EntryRow from './entry.vue'\nimport { mapActions } from 'vuex'\nexport default {\n  components: { EntryRow },\n  methods: {\n    ...mapActions('list', ['save']),\n    addLine() { this.save() }\n  }\n}\n</script>";
    let store = "import { createStore } from 'vuex'\nexport default createStore({ modules: {\n  list: { namespaced: true, actions: {\n    save() {}\n  } }\n} })";
    for (name, body) in [
        ("entry.vue", child),
        ("page.vue", page),
        ("store.ts", store),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let status = compare::git(root, &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 5);
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == child);
    let jump =
        |win: &mut gpui::VisualTestContext, from: &str, needle: &str, to: &str, decl: &str| {
            command_click_at(&view, win, from.find(needle).unwrap() + 2);
            poll_until(&view, win, |s| {
                assert!(!s.settings.lsp_enabled && s.server.is_none());
                assert!(
                    s.reading.notice.is_none() && s.reading.candidates.is_none(),
                    "{} {:?}",
                    s.status,
                    s.reading.notice.as_ref().map(|n| &n.text)
                );
                s.content_loaded && s.content == to && s.session.offset() == to.find(decl).unwrap()
            });
        };
    jump(win, child, "$emit", page, "addLine()");
    jump(win, page, "save()", store, "save()");
    win.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, win, |s| {
        s.content_loaded
            && s.content == page
            && s.session.offset().abs_diff(page.find("save()").unwrap()) < 5
    });
    jump(win, page, "add-item", child, "addItem");
    win.simulate_keystrokes("cmd-b");
    poll_until(&view, win, |s| {
        s.content_loaded
            && s.content == page
            && s.session.offset() == page.find("addLine()").unwrap()
    });
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.content == child);
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}

#[gpui::test]
fn script_jump_fields_and_package_imports_round_trip_offline(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let repo = test_repo(&view, win);
    let root = repo.path();
    let js = "// 中文🙂\nclass Panel {\n  constructor(){ this.rows = [] }\n  run(key) {\n    return this.rows.find(v => v.id === key)\n  }\n}\n";
    let page = "<script>\nimport { connect } from '@vendor/watch/instance'\nexport default {\n  created() { const service = connect() }\n}\n</script>";
    fs::write(root.join("model.js"), js).unwrap();
    fs::write(root.join("page.vue"), page).unwrap();
    let status = compare::git(root, &["status", "--porcelain"]);
    click(win, "refresh");
    poll_until(&view, win, |s| !s.busy && s.files.len() == 4);
    for (file, body, name) in [("file-2", js, "rows"), ("file-3", page, "connect")] {
        click(win, file);
        poll_until(&view, win, |s| s.content_loaded && s.content == body);
        let rect = win.update(|_, cx| view.read(cx).reading.bounds[0].get());
        win.simulate_click(rect.origin + point(px(540.), px(12.)), Modifiers::default());
        let expect = |win: &mut gpui::VisualTestContext, pos| {
            poll_until(&view, win, |s| {
                assert!(!s.settings.lsp_enabled && s.server.is_none());
                assert!(
                    s.reading.notice.is_none() && s.reading.candidates.is_none(),
                    "{} {:?}",
                    s.status,
                    s.reading.notice.as_ref().map(|n| &n.text)
                );
                s.content_loaded
                    && s.content == body
                    && s.session.offset() == pos
                    && s.reading.pending.is_none()
            });
            win.update(|_, cx| assert_eq!(view.read(cx).reader.read(cx).cursor(), pos));
        };
        let from = body.rfind(name).unwrap();
        let to = body.find(name).unwrap();
        command_click_at(&view, win, from + 2);
        expect(win, to);
        win.simulate_keystrokes("alt-f7");
        expect(win, from);
        win.simulate_keystrokes("cmd-b");
        expect(win, to);
        win.simulate_keystrokes("alt-cmd-left");
        expect(win, from);
        win.simulate_keystrokes("cmd-w");
        win.run_until_parked();
        click(win, file);
        poll_until(&view, win, |s| s.content_loaded && s.content == body);
    }
    assert_eq!(compare::git(root, &["status", "--porcelain"]), status);
}
