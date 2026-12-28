//! Real stdio, synthetic capabilities. No installed language server or network required.
#![cfg(unix)]
use alula_code::navigation::{
    SourceId,
    config::LanguageConfig,
    lsp::{
        Client,
        editing::{Editor, Request},
    },
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const SERVICE: &str = r#"
import json, sys, pathlib
log = pathlib.Path(__file__).with_name('packets')
while True:
    header = sys.stdin.buffer.readline()
    if not header: break
    size = int(header.split(b':')[1])
    sys.stdin.buffer.readline()
    msg = json.loads(sys.stdin.buffer.read(size))
    with log.open('a') as out: print(json.dumps(msg),file=out)
    if 'id' not in msg: continue
    method = msg['method']
    params = msg['params']
    result = []
    if method=='initialize':
        result={'capabilities':{'textDocumentSync':{'change':1,'save':{'includeText':True}},
            'signatureHelpProvider':{'triggerCharacters':['(']},
            'completionProvider':{'triggerCharacters':['::']},'documentFormattingProvider':{}}}
    elif method=='textDocument/completion':
        end=params['position']
        if end['character']==99: continue
        result=[{'label':'println','insertTextFormat':2,'textEdit':{'range':{
            'start':dict(end,character=max(0,end['character']-2)), 'end':end},'newText':'println(${1:msg})$0'}}]*60
    elif method=='textDocument/signatureHelp':
        result={'signatures':[{'label':'show(text)','parameters':[{'label':'text'}]}]}
    elif method=='textDocument/formatting':
        result=[{'range':{'start':{'line':0,'character':0},'end':{'line':0,'character':0}},'newText':'  '}]
    body=json.dumps(dict(id=msg['id'],jsonrpc='2.0',result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(body)+body)
    sys.stdout.buffer.flush()
"#;

fn fixture(language: &str, file: &str) -> (tempfile::TempDir, Arc<Client>, Editor) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(file), "").unwrap();
    let source = SourceId::project(&root, Path::new(file)).unwrap();
    let server = dir.path().join("edit.py");
    fs::write(&server, SERVICE).unwrap();
    let command = shell_words::join(["python3", server.to_str().unwrap()]);
    let config=LanguageConfig::parse(&json!({"languages":[{"id":"yaml","extensions":["yaml","yml"],"command":"python3","args":[server]}]}).to_string()).unwrap();
    let client = Arc::new(Client::new([(language.into(), command)].into(), 4).with_config(config));
    let editor = Editor::new(
        client.clone(),
        source,
        Default::default(),
        Default::default(),
        Default::default(),
    );
    (dir, client, editor)
}
fn packets(tmp: &Path, needle: &str) -> Vec<Value> {
    let end = Instant::now() + Duration::from_secs(4);
    loop {
        let data = fs::read_to_string(tmp.join("packets")).unwrap_or_default();
        if data.contains(needle) && data.ends_with('\n') {
            return data
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        }
        assert!(Instant::now() < end, "missing {needle} in {data}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn full_sync_trigger_context_and_edits_across_servers() {
    for (language, file) in [
        ("rust", "demo.rs"),
        ("typescript", "demo.tsx"),
        ("javascript", "demo.js"),
        ("python", "demo.py"),
        ("java", "Demo.java"),
        ("php", "demo.php"),
        ("c", "demo.c"),
        ("yaml", "config.yml"),
    ] {
        let (dir, _client, editor) = fixture(language, file);
        let send = |text: &str, request| {
            editor
                .request(text, text.len(), request, &AtomicBool::new(false))
                .unwrap()
        };
        send("", Request::Complete);
        let items = send("📦pr", Request::Typed).items;
        assert_eq!(items.len(), 40);
        assert_eq!(items[0].range, 4..6);
        assert_eq!(items[0].insert, "println(msg)");
        send("demo::", Request::Typed);
        let sig = send("demo(", Request::Typed).signature.unwrap();
        assert_eq!(&sig.label[sig.active.unwrap()], "text");
        assert_eq!(
            send("demo()", Request::Format).formatted.unwrap(),
            ("  demo()".into(), 8)
        );
        send("demo()", Request::Save);
        drop(editor);
        let messages = packets(dir.path(), "didClose");
        let params = |method: &str| {
            messages
                .iter()
                .filter(|m| m["method"] == method)
                .map(|m| &m["params"])
                .collect::<Vec<_>>()
        };
        let completion = params("textDocument/completion");
        assert_eq!(completion[0]["context"]["triggerKind"], 1);
        assert_eq!(completion[1]["position"]["character"], 4);
        assert_eq!(completion[1]["context"]["triggerKind"], 1);
        assert_eq!(completion[2]["context"]["triggerCharacter"], "::");
        let changes = params("textDocument/didChange");
        assert_eq!(changes.len(), 4);
        assert!(
            changes
                .windows(2)
                .all(|p| p[0]["textDocument"]["version"].as_u64()
                    < p[1]["textDocument"]["version"].as_u64())
        );
        assert_eq!(changes[0]["contentChanges"], json!([{"text":"📦pr"}]));
        assert_eq!(params("textDocument/didSave")[0]["text"], "demo()");
        assert_eq!(params("textDocument/didOpen").len(), 1);
    }
}

#[test]
fn cancelled_completion_releases_shared_transport() {
    let (dir, _client, editor) = fixture("python", "demo.py");
    let cancel = AtomicBool::new(false);
    thread::scope(|scope| {
        let pending =
            scope.spawn(|| editor.request(&"x".repeat(99), 99, Request::Complete, &cancel));
        packets(dir.path(), "textDocument/completion");
        cancel.store(true, Ordering::Relaxed);
        assert!(pending.join().unwrap().is_err());
    });
    let current = editor
        .request("pr", 2, Request::Typed, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(current.items[0].range, 0..2);
    let packets = packets(dir.path(), "$/cancelRequest");
    let id = &packets
        .iter()
        .find(|p| p["method"] == "textDocument/completion")
        .unwrap()["id"];
    assert!(
        packets
            .iter()
            .any(|p| p["method"] == "$/cancelRequest" && p["params"]["id"] == *id)
    );
}

#[test]
fn vue_projects_only_script_ranges() {
    let (_dir, _client, editor) = fixture("vue", "demo.vue");
    let code = "<template>test</template>\n<script lang=\"ts\">pr</script>";
    let complete = |at| {
        editor
            .request(code, at, Request::Typed, &AtomicBool::new(false))
            .unwrap()
    };
    assert!(complete(13).items.is_empty());
    let offset = code.find("pr").unwrap();
    assert_eq!(complete(offset + 2).items[0].range, offset..offset + 2);
    assert!(
        editor
            .request(code, offset, Request::Format, &AtomicBool::new(false))
            .is_err()
    );
}

#[test]
fn edit_reuses_navigation_process_and_releases_document() {
    for (language, file) in [
        ("go", "a.go"),
        ("rust", "a.rs"),
        ("typescript", "a.ts"),
        ("javascript", "a.js"),
        ("python", "a.py"),
        ("java", "A.java"),
        ("vue", "a.vue"),
        ("yaml", "a.yml"),
    ] {
        let (dir, client, editor) = fixture(language, file);
        let id = SourceId::project(&dir.path().join("project"), Path::new(file)).unwrap();
        client.preload(&id, Default::default(), &Default::default());
        let warm = client.process_id();
        // Vue projects a script and custom servers defer startup to the first request.
        if !matches!(language, "vue" | "yaml") {
            assert!(warm.is_some(), "{language}");
        }
        let text = if language == "vue" {
            "<script>中文🚀pr</script>"
        } else {
            "中文🚀pr"
        };
        let at = text.find("pr").unwrap() + 2;
        let cancel = AtomicBool::new(false);
        let reply = editor.request(text, at, Request::Typed, &cancel).unwrap();
        assert_eq!(reply.items.len(), 40);
        let pid = client.process_id().unwrap();
        assert_eq!(warm.unwrap_or(pid), pid, "{language}");
        drop(editor);
        let second = Editor::new(
            client.clone(),
            id,
            Default::default(),
            Default::default(),
            Default::default(),
        );
        second.request(text, at, Request::Sync, &cancel).unwrap();
        assert_eq!(client.process_id(), Some(pid));
        drop(second);
        let messages = packets(dir.path(), "didClose");
        assert_eq!(
            messages
                .iter()
                .filter(|m| m["method"] == "initialize")
                .count(),
            1
        );
        assert!(client.release_idle(Duration::ZERO));
        assert!(client.process_id().is_none());
    }
}

#[test]
fn python_without_formatting_never_requests_it() {
    let (dir, client, editor) = fixture("python", "main.py");
    fs::write(
        dir.path().join("edit.py"),
        SERVICE.replace(",'documentFormattingProvider':{}", ""),
    )
    .unwrap();
    let text = "中文🚀pr";
    let send = |request| editor.request(text, text.len(), request, &AtomicBool::new(false));
    assert!(!send(Request::Sync).unwrap().format_supported);
    let pid = client.process_id().unwrap();
    for _ in 0..3 {
        assert!(
            send(Request::Format)
                .err()
                .unwrap()
                .to_string()
                .contains("不支持格式化")
        );
    }
    assert_eq!(send(Request::Typed).unwrap().items.len(), 40);
    drop(editor);
    let messages = packets(dir.path(), "didClose");
    assert!(
        messages
            .iter()
            .all(|m| m["method"] != "textDocument/formatting")
    );
    assert_eq!(client.process_id(), Some(pid));
}
