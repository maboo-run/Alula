//! Local stdio fixture for both the navigation and GPUI integration tests.
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub fn install(root: &Path) -> (PathBuf, PathBuf) {
    let sdk = root.join("my sdk");
    fs::create_dir_all(sdk.join("src")).unwrap();
    fs::write(sdk.join("src/lib.lua"), "func render()").unwrap();
    fs::write(sdk.join("src/other.txt"), "func render()").unwrap();
    fs::write(sdk.join("private.lua"), "func render()").unwrap();
    let server = root.join("my server");
    fs::write(&server, r#"#!/usr/bin/env python3
import json,sys,os,pathlib
def read():
    n = int(sys.stdin.buffer.readline().split(b':')[1])
    assert sys.stdin.buffer.readline()==b'\r\n'
    return json.loads(sys.stdin.buffer.read(n))
def reply(p,result):
    b=json.dumps(dict(id=p['id'],jsonrpc="2.0",result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(b)+b)
    sys.stdout.buffer.flush()
sdk = pathlib.Path(os.environ['LUA_HOME'])
assert sys.argv[1:]==['--root='+str(sdk), 'x y', '$HOME']
p=read()
reply(p,{'capabilities':{}})
assert read()['method']=='initialized'
for method in ['definition','references','implementation']:
    doc=read()['params']['textDocument']
    assert doc['languageId']=='lua'
    p=read()
    assert p['method']=='textDocument/'+method
    reply(p,[dict(uri=(sdk/file).as_uri(),range=dict(start=dict(line=0,character=5))) for file in ['src/lib.lua','src/other.txt','private.lua']])
    assert read()['method']=='textDocument/didClose'
"#).unwrap();
    fs::set_permissions(&server, fs::Permissions::from_mode(0o755)).unwrap();
    (server, sdk)
}

pub fn settings(command: &Path, sdk: &Path) -> String {
    serde_json::json!({
        "languages":[{ "id":"lua", "command":command,
            "args":["--root=${sdk}","x y","$HOME"], "extensions":["lua"],
            "sdk":{"root":sdk,"env":"LUA_HOME","sources":["src"]}
        }]
    })
    .to_string()
}
