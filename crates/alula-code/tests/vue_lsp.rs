#![cfg(unix)]
#[path = "../../../tests/support/vue_server.rs"]
mod vue_server;
use alula_code::navigation::*;
use std::{fs, path::Path, sync::atomic::AtomicBool};
use vue_server::*;

#[test]
fn shared_package_instance_follows_the_factory_and_its_non_error_assignment() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    service(root);
    let client = lsp::Client::new(
        ["vue", "javascript", "typescript"]
            .into_iter()
            .map(|lang| (lang.into(), cmd.clone()))
            .collect(),
        3,
    );
    for (file, page) in [
        (
            "page.vue",
            format!("<template>🧭</template><script>{USE_SERVICE}</script>"),
        ),
        (
            "setup.vue",
            format!("<script setup lang=\"ts\">{USE_SERVICE}</script>"),
        ),
        ("page.js", USE_SERVICE.to_owned()),
        ("page.ts", USE_SERVICE.to_owned()),
    ] {
        fs::write(root.join(file), &page).unwrap();
        for intent in [Intent::Smart, Intent::Declaration, Intent::Implementations] {
            let r = jump(root, file, "publish(", intent, Some(&client));
            assert_eq!(r.targets.len(), 1, "{file} {intent:?} {r:?}");
            let t = &r.targets[0];
            assert_eq!(t.source.path(), Path::new("client.js"));
            assert!(t.source.git_path().is_none() && t.verify(CLIENT));
            assert_eq!(t.position.offset(CLIENT), CLIENT.find("publish"));
            assert_eq!(r.server.unwrap().phase, lsp::Phase::Matched);
        }
        assert!(
            jump(root, file, "publish(", Intent::Smart, None)
                .targets
                .is_empty()
        );
        fs::write(
            root.join(file),
            page.replace("const client = readClient()", "const client = {}"),
        )
        .unwrap();
        assert!(
            jump(root, file, "publish(", Intent::Smart, Some(&client))
                .targets
                .is_empty()
        );
    }
    let local = USE_SERVICE.replace("@demo/metrics/instance", "./local");
    fs::write(root.join("local.js"), SERVICE).unwrap();
    fs::write(root.join("client.js"), CLIENT).unwrap();
    fs::write(root.join("local.vue"), format!("<script>{local}</script>")).unwrap();
    let r = jump(root, "local.vue", "publish(", Intent::Smart, None);
    assert_eq!(r.targets.len(), 1, "{r:?}");
    assert_eq!(r.targets[0].source.git_path(), Some(Path::new("client.js")));
    assert_eq!(r.targets[0].position.offset(CLIENT), CLIENT.find("publish"));
}

#[test]
fn cyclic_assignments_do_not_hide_the_real_initializer_or_exhaust_the_search() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("client.js"), CLIENT).unwrap();
    fs::write(
        root.join("service.js"),
        "import { build } from './client'
         let cache = null, alias = null
         function start() { cache = alias; alias = cache; cache = build({}) }
         export function current() { return cache }",
    )
    .unwrap();
    let local = USE_SERVICE.replace("@demo/metrics/instance", "./service");
    fs::write(root.join("page.js"), local).unwrap();
    let r = jump(root, "page.js", "publish(", Intent::Smart, None);
    assert!(!r.truncated, "{r:?}");
    assert_eq!(r.targets.len(), 1, "{r:?}");
    assert_eq!(r.targets[0].source.git_path(), Some(Path::new("client.js")));
    assert_eq!(r.targets[0].position.offset(CLIENT), CLIENT.find("publish"));
}

#[test]
fn vue_scripts_accept_only_compatible_sdk_declarations() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    install_sdk(tools.path());
    let client = lsp::Client::new([("vue".into(), cmd)].into(), 3)
        .with_languages(Some(["vue".into()].into()));
    let roots = [("node".into(), tools.path().to_owned())].into();
    for tag in ["<script>", r#"<script setup lang="ts">"#] {
        let page =
            format!("<template>测试</template>{tag}\n{FACTORY}\nPromise.resolve(0)\n</script>");
        fs::write(root.join("page.vue"), &page).unwrap();
        let source = SourceId::project(root, Path::new("page.vue")).unwrap();
        let resolve_at = |offset| {
            resolve_with_tools(
                None,
                Query {
                    source: &source,
                    text: &page,
                    offset,
                    intent: Intent::Smart,
                    cancel: &AtomicBool::new(false),
                },
                &[],
                Default::default(),
                &roots,
                Some(&client),
            )
            .unwrap()
        };
        let r = resolve_at(page.find("Promise").unwrap() + 2);
        assert_eq!(r.targets.len(), 1, "{r:?}");
        let t = &r.targets[0];
        assert_eq!(t.source.path(), Path::new(SDK_FILE));
        assert!(t.source.git_path().is_none() && t.verify(SDK_TEXT));
        assert_eq!(t.position.offset(SDK_TEXT), SDK_TEXT.find("new "));
        assert_eq!(t.evidence, Evidence::LanguageServer);
        let r = resolve_at(page.rfind("Promise").unwrap() + 2);
        assert_eq!(r.targets.len(), 2, "{r:?}");
        assert!(
            r.targets
                .iter()
                .all(|t| t.source.path() == Path::new(SDK_FILE))
        );
    }
}

#[test]
fn unresolved_factory_reports_only_a_declared_missing_package() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    let client = lsp::Client::new(
        ["vue", "javascript", "typescript"]
            .into_iter()
            .map(|lang| (lang.into(), cmd.clone()))
            .collect(),
        3,
    );
    fs::write(root.join("package.json"), MANIFEST).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    for (file, page) in [
        ("src/page.vue", format!("<script>{FACTORY}</script>")),
        (
            "src/setup.vue",
            format!("<script setup lang=\"ts\">{FACTORY}</script>"),
        ),
        ("src/page.js", FACTORY.to_owned()),
        ("src/page.ts", FACTORY.to_owned()),
    ] {
        fs::write(root.join(file), &page).unwrap();
        let r = jump(root, file, "markStep", Intent::Smart, Some(&client));
        assert!(r.targets.is_empty(), "{r:?}");
        assert_eq!(r.server.as_ref().unwrap().phase, lsp::Phase::MissingPackage);
        assert!(
            r.server.as_ref().unwrap().detail.contains("@demo/observer"),
            "{file} {r:?}"
        );
        assert!(
            jump(root, file, "markStep", Intent::Smart, None)
                .server
                .is_none()
        );
        for other in [
            page.replace("const observer = make()", "const observer = {}"),
            page.replace("@demo/observer", "@demo/unknown"),
            page.replace("created()", "created(make)"),
        ] {
            fs::write(root.join(file), other).unwrap();
            let r = jump(root, file, "markStep", Intent::Smart, Some(&client));
            assert_eq!(r.server.unwrap().phase, lsp::Phase::Empty);
        }
    }
    fs::write(
        root.join("src/page.vue"),
        format!("<script>{FACTORY}</script>"),
    )
    .unwrap();
    fs::create_dir_all(root.join("node_modules/@demo/observer")).unwrap();
    let r = jump(
        root,
        "src/page.vue",
        "markStep",
        Intent::Smart,
        Some(&client),
    );
    assert_eq!(r.server.unwrap().phase, lsp::Phase::Empty);
}

#[test]
#[ignore = "requires local Node.js, TypeScript and typescript-language-server"]
fn installed_typescript_standard_library_and_factory_methods() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let pkg = root.join("node_modules/@demo/observer");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(root.join("package.json"), MANIFEST).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"@demo/observer","version":"1.0.0"}"#,
    )
    .unwrap();
    let lib = "class Observer {\n  markStep(step) { return step }\n}\nexport function getObserver() { return new Observer() }\n";
    fs::write(pkg.join("factory.js"), lib).unwrap();
    let js = "import {getObserver} from '@demo/observer/factory'\nconst observer = getObserver()\nobserver && observer.markStep('start')\nconst job = new Promise(resolve => resolve(1))\nPromise.all([job])\nconst list = [1,2].map(n => n + 1)\ndocument.querySelector('b')\n";
    let client = lsp::Client::new(Default::default(), 10);
    let mut failures = vec![];
    for (file, text) in [
        ("options.vue", format!("<script>{js}</script>")),
        (
            "setup.vue",
            format!("<script setup lang=\"ts\">{js}</script>"),
        ),
        ("plain.js", js.to_owned()),
        ("plain.ts", js.to_owned()),
    ] {
        fs::write(root.join(file), text).unwrap();
        for needle in [
            "Promise(resolve",
            "all([job])",
            "map(n",
            "querySelector('b')",
            "markStep('start')",
        ] {
            let r = jump(root, file, needle, Intent::Smart, Some(&client));
            let ok = (!needle.starts_with("Promise") || r.targets.len() == 1)
                && r.targets.iter().any(|t| {
                    let text = t.source.read(8 * 1024 * 1024).unwrap();
                    let other = needle.starts_with("markStep");
                    t.source.git_path().is_none()
                        && t.evidence == Evidence::LanguageServer
                        && t.verify(&text)
                        && if other {
                            t.source.path() == Path::new("factory.js")
                                && t.position.offset(&text) == lib.find("markStep")
                        } else {
                            t.source
                                .path()
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .starts_with("lib.")
                                && if needle.starts_with("Promise") {
                                    t.line.starts_with("new ")
                                } else {
                                    t.line.contains(needle.split('(').next().unwrap())
                                }
                        }
                });
            eprintln!(
                "{file} {needle} ok={ok} {:?} {:?}",
                r.server,
                r.targets
                    .iter()
                    .take(6)
                    .map(|t| (t.source.display(), t.position.row + 1, &t.line))
                    .collect::<Vec<_>>()
            );
            if !ok {
                failures.push((file, needle));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "requires local Node.js, TypeScript and typescript-language-server"]
fn installed_typescript_server_navigates_vue_dependencies() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let pkg = root.join("node_modules/@demo/metrics");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"private":true,"dependencies":{"@demo/metrics":"2.1.0"}}"#,
    )
    .unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"@demo/metrics","version":"2.1.0","main":"instance.js"}"#,
    )
    .unwrap();
    fs::write(pkg.join("instance.js"), BODY).unwrap();
    fs::write(
        pkg.join("typed.d.ts"),
        "export declare function trace(): number;\n",
    )
    .unwrap();
    fs::write(
        pkg.join("typed.js"),
        "export function trace() { return 0 }\n",
    )
    .unwrap();
    fs::write(root.join("page.vue"), OPTIONS).unwrap();
    fs::write(root.join("setup.vue"), SETUP).unwrap();
    let typed = "<template><button @click=\"start()\">按钮</button></template>\n<script setup lang=\"ts\">\nimport { trace as start } from '@demo/metrics/typed';\nimport * as api from '@demo/metrics/typed';\nconst n: number = start(); api.trace()\n</script>";
    fs::write(root.join("typed.vue"), typed).unwrap();
    let client =
        lsp::Client::new(Default::default(), 10).with_languages(Some(["vue".to_string()].into()));
    let mut failed = vec![];
    for (file, needle, intent, dest, token) in [
        ("page.vue", "track()", Intent::Smart, "instance.js", "track"),
        (
            "page.vue",
            "track()",
            Intent::Implementations,
            "instance.js",
            "track",
        ),
        (
            "page.vue",
            "track }",
            Intent::Declaration,
            "instance.js",
            "track",
        ),
        (
            "setup.vue",
            "send()</script>",
            Intent::Smart,
            "instance.js",
            "track",
        ),
        (
            "setup.vue",
            "send()\"",
            Intent::Smart,
            "instance.js",
            "track",
        ),
        (
            "typed.vue",
            "start();",
            Intent::Smart,
            "typed.d.ts",
            "trace",
        ),
        (
            "typed.vue",
            "start()\"",
            Intent::Smart,
            "typed.d.ts",
            "trace",
        ),
        (
            "typed.vue",
            "trace()\n",
            Intent::Smart,
            "typed.d.ts",
            "trace",
        ),
        (
            "typed.vue",
            "start();",
            Intent::Implementations,
            "typed.js",
            "trace",
        ),
    ] {
        let r = jump(root, file, needle, intent, Some(&client));
        let text = fs::read_to_string(pkg.join(dest)).unwrap();
        let correct = r.targets.iter().any(|t| {
            t.evidence == Evidence::LanguageServer
                && t.source.git_path().is_none()
                && t.source.root().join(t.source.path()) == pkg.canonicalize().unwrap().join(dest)
                && t.verify(&text)
                && t.position.offset(&text) == text.find(token)
        });
        eprintln!(
            "{file} {needle:?} {intent:?} -> {dest} ok={correct} {:?}",
            r.server
        );
        if !correct {
            eprintln!(
                "actual {:?}",
                r.targets
                    .iter()
                    .map(|t| t.source.display())
                    .collect::<Vec<_>>()
            );
            failed.push((file, needle, intent));
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

const SETUP: &str = "<template><button @click=\"send()\">测试</button></template>😀<script setup lang=\"ts\">import { track as send } from '@demo/metrics/instance'; const label = '🧭'; send()</script>";

#[test]
fn npm_single_file_components_can_be_read_from_tags_and_specifiers() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    let widget = "<template><b>hello</b></template>";
    let file = "node_modules/@demo/metrics/Card.vue";
    fs::write(root.join(file), widget).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let options = "<template><stats-card/></template>\n<script>import Card from '@demo/metrics/Card.vue'; export default {components: { StatsCard: Card } }</script>";
    let setup = "<template><stats-card/></template>\n<script setup lang=\"ts\">import StatsCard from '@demo/metrics/Card.vue'</script>";
    let client = lsp::Client::new([("vue".into(), cmd)].into(), 3);
    for page in [options, setup] {
        fs::write(root.join("src/Card.vue"), page).unwrap();
        for needle in ["stats-card", "Card from", "metrics/Card.vue"] {
            let r = jump(root, "src/Card.vue", needle, Intent::Smart, Some(&client));
            assert_eq!(r.targets.len(), 1, "{r:?}");
            let t = &r.targets[0];
            assert_eq!(
                t.source.root().join(t.source.path()),
                root.canonicalize().unwrap().join(file),
                "{r:?}"
            );
            assert!(t.source.git_path().is_none() && t.verify(widget));
            assert_eq!(t.position.offset(widget), Some(0));
        }
    }
    assert!(client.process_id().is_none());
}

fn jump(
    root: &Path,
    file: &str,
    needle: &str,
    intent: Intent,
    client: Option<&lsp::Client>,
) -> Resolution {
    let source = SourceId::project(root, Path::new(file)).unwrap();
    let text = source.read(1024 * 1024).unwrap();
    resolve_with_server(
        None,
        Query {
            source: &source,
            text: &text,
            offset: text.find(needle).unwrap() + 1,
            intent,
            cancel: &AtomicBool::new(false),
        },
        &[],
        Default::default(),
        client,
    )
    .unwrap()
}

fn check_target(root: &Path, r: Resolution) {
    assert_eq!(r.targets.len(), 1, "{r:?}");
    let t = &r.targets[0];
    assert_eq!(t.evidence, Evidence::LanguageServer, "{r:?}");
    assert!(
        matches!(t.source.origin(),Origin::Dependency{module,version,..} if module=="@demo/metrics" && version=="2.1.0"),
        "{t:?}"
    );
    assert!(t.source.git_path().is_none());
    assert_eq!(
        t.source.root().join(t.source.path()),
        root.canonicalize().unwrap().join(FILE)
    );
    assert_eq!(t.position.offset(BODY), BODY.find("track"));
    assert!(t.verify(BODY));
    assert_eq!(r.server.unwrap().language, "vue");
}

#[test]
fn vue_dependency_from_options_setup_alias_template_and_module_path() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    fs::write(root.join("setup.vue"), SETUP).unwrap();
    let client = lsp::Client::new([("vue".into(), cmd)].into(), 3);
    let local = jump(root, "page.vue", "local();", Intent::Smart, Some(&client));
    assert_eq!(
        local.targets[0].position.offset(OPTIONS),
        OPTIONS.rfind("local")
    );
    assert!(local.server.is_none());
    client.preload(
        &SourceId::project(root, Path::new("page.vue")).unwrap(),
        Default::default(),
        &Default::default(),
    );
    assert!(!tools.path().join("events").exists());
    for (file, needle, intent) in [
        ("page.vue", "track()", Intent::Smart),
        ("page.vue", "track()", Intent::Implementations),
        ("page.vue", "track }", Intent::Declaration),
        ("page.vue", "@demo", Intent::Smart),
        ("setup.vue", "send()</script>", Intent::Smart),
        ("setup.vue", "send()\"", Intent::Smart),
    ] {
        check_target(root, jump(root, file, needle, intent, Some(&client)));
    }
    assert_eq!(
        fs::read_to_string(tools.path().join("events"))
            .unwrap()
            .matches("start\n")
            .count(),
        1
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn vue_offline_or_unavailable_keeps_import_and_rejects_broken_dependency() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    let client = lsp::Client::new([("vue".into(), cmd)].into(), 3);
    let unavailable = lsp::Client::new([("vue".into(), "/missing/alula-vue".into())].into(), 3);
    fs::write(
        root.join("node_modules/@demo/metrics/package.json"),
        r#"{"name":"another"}"#,
    )
    .unwrap();
    for server in [None, Some(&client), Some(&unavailable)] {
        let r = jump(root, "page.vue", "track()", Intent::Smart, server);
        assert_eq!(r.targets.len(), 1, "{r:?}");
        assert_eq!(r.targets[0].position.offset(OPTIONS), OPTIONS.find("track"));
        assert_eq!(r.server.is_some(), server.is_some());
        assert_eq!(r.targets[0].source.git_path(), Some(Path::new("page.vue")));
    }
}

#[test]
fn only_vue_may_launch_even_if_another_language_has_a_custom_command() {
    let project = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let root = project.path();
    let cmd = install(root, tools.path());
    let custom = config::LanguageConfig::parse(
        &serde_json::json!({"languages":[
            {"id":"lua","extensions":["lua"],"command":tools.path().join("typescript-test")}
        ]})
        .to_string(),
    )
    .unwrap();
    let client = lsp::Client::new(
        lsp::SERVERS
            .iter()
            .map(|(id, _, _)| (id.to_string(), cmd.clone()))
            .collect(),
        3,
    )
    .with_config(custom)
    .with_languages(Some(["vue".to_string()].into()));
    for ext in [
        "js", "jsx", "ts", "tsx", "go", "java", "php", "c", "py", "rs", "lua",
    ] {
        let path = format!("main.{ext}");
        let source = SourceId::project(root, Path::new(&path)).unwrap();
        assert!(!client.enabled_for(source.path()));
        fs::write(root.join(&path), "function test() {}\ntest()").unwrap();
        client.preload(&source, Default::default(), &Default::default());
        if ["js", "ts", "tsx"].contains(&ext) {
            let result = jump(root, &path, "\ntest()", Intent::Declaration, Some(&client));
            assert!(result.server.is_none());
        }
    }
    assert!(client.process_id().is_none());
    assert!(!tools.path().join("events").exists());
    check_target(
        root,
        jump(root, "page.vue", "track()", Intent::Smart, Some(&client)),
    );
    let disabled = client.with_languages(Some(Default::default()));
    let r = jump(root, "page.vue", "track()", Intent::Smart, Some(&disabled));
    assert!(r.server.is_none());
    assert_eq!(r.targets[0].position.offset(OPTIONS), OPTIONS.find("track"));
}
