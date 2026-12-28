//! Stdio fixture shared by the navigation and virtual-window tests.
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

pub const OPTIONS: &str = "<template>中文</template>\n<script>\nimport { track } from '@demo/metrics/instance'\nexport default { created() { this.local(); track() }, methods: { local() {} } }\n</script>";
pub const BODY: &str = "// 测试\nexport function track() {}\n";
pub const FILE: &str = "node_modules/@demo/metrics/instance.js";
pub const SDK_FILE: &str = "lib/node_modules/typescript/lib/lib.es2015.promise.d.ts";
pub const SDK_TEXT: &str =
    "interface PromiseConstructor {\n  new <T>(executor: Executor<T>): Promise<T>;\n}\n";
pub const FACTORY: &str = "import { create as make } from '@demo/observer/factory'\nexport default { async created() {\n  const observer = make()\n  observer && observer.markStep('init')\n  return new Promise(resolve => resolve(1))\n} }";
pub const MANIFEST: &str = r#"{"private":true,"dependencies":{"@demo/observer":"1.0.0"}}"#;
pub const SERVICE: &str = "import { build } from './client'\nlet active = null\nconst fallback = { publish() {} }\nexport function setup(opts) {\n  try { active = build(opts) } catch (e) { active = fallback }\n}\nfunction unrelated(active) { active = { publish() {} } }\nexport function current() { return active }\n";
pub const CLIENT: &str = "export function build(opts) {\n  const client = { publish: function (value) { return opts.send(value) } }\n  return client\n}\n";
pub const USE_SERVICE: &str = "import { current as readClient } from '@demo/metrics/instance'\nconst label = '🧭'; const client = readClient()\nclient && client.publish('ready')\n";

pub fn service(root: &Path) {
    fs::write(root.join(FILE), SERVICE).unwrap();
    fs::write(root.join("node_modules/@demo/metrics/client.js"), CLIENT).unwrap();
}

pub fn install_sdk(tools: &Path) {
    fs::create_dir_all(tools.join("bin")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", tools.join("bin/node")).unwrap();
    fs::create_dir_all(tools.join(SDK_FILE).parent().unwrap()).unwrap();
    fs::write(tools.join(SDK_FILE), SDK_TEXT).unwrap();
    fs::write(tools.join("lib/node_modules/other.py"), SDK_TEXT).unwrap();
    fs::write(tools.join("elsewhere.d.ts"), SDK_TEXT).unwrap();
}

pub fn install(root: &Path, tools: &Path) -> String {
    fs::create_dir_all(root.join("node_modules/@demo/metrics")).unwrap();
    fs::write(root.join(FILE), BODY).unwrap();
    fs::write(
        root.join("node_modules/@demo/metrics/package.json"),
        r#"{"name":"@demo/metrics","version":"2.1.0"}"#,
    )
    .unwrap();
    fs::write(root.join("page.vue"), OPTIONS).unwrap();
    let server = tools.join("typescript-test");
    fs::write(&server, r#"#!/usr/bin/python3
import sys,json,pathlib
log=pathlib.Path(__file__).with_name("events")
def event(text):
    with log.open('a') as f: print(text,file=f)
event("start")
while True:
    line=sys.stdin.buffer.readline()
    if not line: break
    n=int(line.split(b':')[1])
    assert sys.stdin.buffer.readline()==b'\r\n'
    p=json.loads(sys.stdin.buffer.read(n))
    method=p["method"]
    if method=="textDocument/didOpen":
        doc=p["params"]["textDocument"]
        event(doc['uri'])
        continue
    if 'id' not in p: continue
    if method=="initialize":
        assert p["params"]["initializationOptions"]["tsserver"]["useSyntaxServer"]=="never"
        result={"capabilities":{}}
    else:
        point=p['params']['position']
        code=doc['text'].split('\n')[point['line']].encode('utf-16-le')[2*point['character']:].decode('utf-16-le')
        event(method+" "+code)
        assert '<template' not in doc["text"] and '<script' not in doc["text"]
        assert doc['uri'].endswith({"javascript":".js","typescript":".ts"}[doc["languageId"]])
        uri=(pathlib.Path.cwd()/"node_modules/@demo/metrics/instance.js").as_uri()
        result=[dict(uri=uri,range=dict(start=dict(line=1,character=16)))] if code.startswith(('track','send','@demo')) else []
        if code.startswith('readClient('):
            result=[dict(uri=uri,range=dict(start=dict(line=7,character=16)))]
        if code.startswith('Promise'):
            result=[dict(uri=(log.resolve().parent/name).as_uri(),range=dict(start=dict(line=1,character=2))) for name in
                    ['lib/node_modules/typescript/lib/lib.es2015.promise.d.ts','lib/node_modules/other.py','elsewhere.d.ts']]
            result.insert(0,dict(uri=result[0]['uri'],range=dict(start=dict(line=0,character=10))))
    b=json.dumps(dict(id=p['id'],jsonrpc='2.0',result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(b)+b)
    sys.stdout.buffer.flush()
"#).unwrap();
    fs::set_permissions(&server, fs::Permissions::from_mode(0o755)).unwrap();
    format!("\"{}\"", server.display())
}
