#[cfg(unix)]
#[path = "../../../tests/support/config_server.rs"]
mod config_server;
use alula_code::navigation::config::LanguageConfig;
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn validates_extensions_paths_and_ambiguous_rules() {
    let lua = json!({"id":"lua","extensions":[".lua","luau"],"command":"lua-language-server"});
    let parse = |entries| LanguageConfig::parse(&json!({"languages":entries}).to_string());
    let config = parse(json!([lua])).unwrap();
    assert_eq!(config.language_for(Path::new("foo.LUA")), Some("lua"));
    assert_eq!(config.language_for(Path::new("foo.luau")), Some("lua"));
    assert_eq!(config.language_for(Path::new("lua")), None);
    for bad in [
        json!({"extensions":["LUA"],"id":"other"}),
        json!({"id":"lua","extensions":["au"]}),
        json!({"extensions":["a/b"]}),
        json!({"extensions":[]}),
        json!({"arg":["--bad"]}),
        json!({"command":"./server"}),
        json!({"virtual_documents":{"scheme":"file","method":"test/source"}}),
        json!({"virtual_documents":{"scheme":"https","method":"test/source"}}),
        json!({"virtual_documents":{"scheme":"server","method":""}}),
        json!({"args":["${sdk}"]}),
        json!({"sdk":{"root":"./toolchain"}}),
        json!({"sdk":{"root":"/usr","sources":["../file"]}}),
        json!({"sdk":{"root":"/usr","env":"BAD=ENV"}}),
    ] {
        let mut entry = json!({"id":"other","extensions":["au"],"command":"other"});
        entry
            .as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        assert!(parse(json!([lua, entry])).is_err(), "{entry}");
    }
}

#[test]
fn user_file_is_optional_and_example_is_inert_and_never_overwritten() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config/languages.json");
    assert!(LanguageConfig::load(&path).unwrap().is_empty());
    LanguageConfig::create_example(&path).unwrap();
    assert!(LanguageConfig::load(&path).unwrap().is_empty());
    fs::write(&path, "invalid!").unwrap();
    assert!(LanguageConfig::create_example(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "invalid!");
    assert!(LanguageConfig::load(&path).is_err());
}

#[cfg(unix)]
#[test]
fn user_server_receives_language_args_and_sdk_and_navigates_read_only_sources() {
    use alula_code::navigation::{lsp::Client, *};
    use std::{os::unix::fs::symlink, sync::atomic::AtomicBool};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("repo");
    fs::create_dir(&project).unwrap();
    let (server, sdk) = config_server::install(&root);
    let make_client = |command: &Path, sdk: &Path| {
        let config = LanguageConfig::parse(&config_server::settings(command, sdk)).unwrap();
        Client::new(Default::default(), 4).with_config(config)
    };
    let text = "render()";
    fs::write(project.join("main.LUA"), text).unwrap();
    let src = SourceId::project(&project, Path::new("main.LUA")).unwrap();
    let cancel = AtomicBool::new(false);
    let query = |client: &Client, intent| {
        resolve_with_server(
            None,
            Query {
                source: &src,
                text,
                offset: 1,
                intent,
                cancel: &cancel,
            },
            &[],
            Default::default(),
            Some(client),
        )
    };
    let client = make_client(&server, &sdk);
    for intent in [Intent::Smart, Intent::References, Intent::Implementations] {
        let result = query(&client, intent).unwrap();
        assert_eq!(result.targets.len(), 1, "{}", client.status());
        let hit = &result.targets[0];
        assert_eq!(hit.source.git_path(), None);
        assert_eq!(hit.source.root(), sdk);
        assert_eq!(hit.source.path(), Path::new("src/lib.lua"));
        assert_eq!(hit.position, Position { row: 0, byte: 5 });
        assert_eq!(hit.evidence, Evidence::LanguageServer);
    }
    let unsafe_server = project.join("server");
    fs::copy(&server, &unsafe_server).unwrap();
    let link = root.join("link");
    symlink(&unsafe_server, &link).unwrap();
    let bin_dir = root.join("bin");
    symlink(&project, &bin_dir).unwrap();
    symlink(&server, project.join("outside")).unwrap();
    for client in [
        make_client(&link, &sdk),
        make_client(&server, &project),
        make_client(&bin_dir.join("outside"), &sdk),
    ] {
        let _ = query(&client, Intent::Smart);
        assert!(client.status().contains("项目目录"), "{}", client.status());
    }
}

#[test]
fn custom_command_overrides_builtin_and_preserves_offline_navigation() {
    use alula_code::navigation::{lsp::Client, *};
    use std::sync::atomic::AtomicBool;
    let tmp = tempfile::tempdir().unwrap();
    let text = "fn render() {}\nfn main() { render(); }";
    fs::write(tmp.path().join("app.rs"), text).unwrap();
    let src = SourceId::project(tmp.path(), Path::new("app.rs")).unwrap();
    let config=LanguageConfig::parse(r#"{"languages":[{"id":"custom-rust","extensions":["rs"],"command":"alula-missing-custom-server-for-test"}]}"#).unwrap();
    let client = Client::new(
        [("rust".into(), "alula-missing-builtin-for-test".into())].into(),
        2,
    )
    .with_config(config);
    let result = resolve_with_server(
        None,
        Query {
            source: &src,
            text,
            offset: text.rfind("render").unwrap(),
            intent: Intent::Smart,
            cancel: &AtomicBool::new(false),
        },
        &[],
        Default::default(),
        Some(&client),
    )
    .unwrap();
    assert_eq!(result.targets.len(), 1);
    assert_eq!(result.targets[0].position, Position { row: 0, byte: 3 });
    assert_eq!(result.targets[0].source, src);
    assert!(client.status().contains("custom-rust"));
    assert!(client.status().contains("内置导航"));
}

#[cfg(unix)]
#[test]
fn virtual_documents_are_scoped_cached_and_reusable() {
    use alula_code::navigation::{lsp::Client, *};
    use std::{os::unix::fs::PermissionsExt, sync::atomic::AtomicBool};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let repo = root.join("project");
    fs::create_dir(&repo).unwrap();
    let cmd = root.join("lua-server");
    fs::write(&cmd,r#"#!/usr/bin/env python3
import sys,json
sent=set()
while True:
    line=sys.stdin.buffer.readline()
    if not line:break
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    packet=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in packet: continue
    method=packet['method']
    if method=='initialize': result={'capabilities':{}}
    elif method=='lua/source':
        uri=packet['params']['uri']
        assert uri not in sent
        sent.add(uri)
        result='🧩 render helper' if uri.endswith('render.lua') else '🧩 helper'+(' '*(2*1024*1024))
    else:
        assert method=='textDocument/definition'
        origin=packet['params']['textDocument']['uri']
        target='helper' if origin=='luasrc://sdk/render.lua' else 'render'
        result=[dict(uri=u,range=dict(start=dict(line=0,character=3))) for u in ['https://sdk/bad.lua','luasrc://sdk/bad.txt','luasrc://sdk/'+target+'.lua']]
    data=json.dumps(dict(id=packet['id'],jsonrpc="2.0",result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
    fs::set_permissions(&cmd, fs::Permissions::from_mode(0o755)).unwrap();
    let config=LanguageConfig::parse(&json!({"languages":[{"id":"lua","extensions":["lua"],"command":cmd,"virtual_documents":{"scheme":"luasrc","method":"lua/source"}}]}).to_string()).unwrap();
    let client = Client::new(Default::default(), 4).with_config(config);
    let src = SourceId::project(&repo, Path::new("main.lua")).unwrap();
    let resolve = |id: &SourceId, text: &str, offset| {
        let r = resolve_with_server(
            None,
            Query {
                source: id,
                text,
                offset,
                intent: Intent::Declaration,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            Some(&client),
        )
        .unwrap();
        assert_eq!(r.targets.len(), 1, "{}", client.status());
        r.targets[0].clone()
    };
    let t = resolve(&src, "render()", 1);
    assert_eq!(t, resolve(&src, "render()", 1));
    assert!(t.source.git_path().is_none());
    let body = t.source.read(1024).unwrap();
    assert_eq!(t.position.offset(&body), body.find("render"));
    let helper = resolve(&t.source, &body, body.find("helper").unwrap());
    assert!(helper.source.path().ends_with("helper.lua"));
    assert!(helper.source.read(4).is_err());
    assert!(helper.source.read(3 * 1024 * 1024).unwrap().len() > 2 * 1024 * 1024);
    assert!(!client.release_idle(std::time::Duration::from_secs(180)));
    assert!(client.release_idle(std::time::Duration::ZERO));
    assert!(client.process_id().is_none());
    let next = resolve(&t.source, &body, body.find("helper").unwrap());
    assert_eq!(next.source.display(), helper.source.display());
    assert!(client.process_id().is_some());
    drop(client);
    assert!(helper.verify(&helper.source.read(3 * 1024 * 1024).unwrap()));
    let snapshot = helper.source.root().to_owned();
    fs::write(snapshot.join(helper.source.path()), "modified").unwrap();
    assert!(helper.source.read(1024).is_err());
    drop(helper);
    assert!(!snapshot.exists());
    assert_eq!(fs::read_dir(repo).unwrap().count(), 0);
}
