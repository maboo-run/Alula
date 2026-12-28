#![cfg(unix)]
use alula_code::{SymbolIndex, list_files, navigation::*};
use std::{fs, path::Path, sync::atomic::AtomicBool};

const SOURCE: &str = "package x
type Task interface {
 Run()
}
type Other interface { Run() }
type Worker struct{}
func (w Worker) Run() {}
func call(t Task) { t.Run() }
func helper() {}
func invoke() { helper() }
type Alias = Task
func (w Worker) Stop() {}
";
const MOCK: &str = "package x
type MockWorker struct{}
func (w MockWorker) Run() {}
type AlsoTask interface { Run() }
";

// Return both directions, including self, duplicates, and an interface in
// the same generated file as a real mock implementation.
#[test]
fn go_implementation_results_follow_the_clicked_direction() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("work.go"), SOURCE).unwrap();
    fs::write(root.join("work_mock.go"), MOCK).unwrap();
    let source = SourceId::project(&root, Path::new("work.go")).unwrap();
    let files = list_files(&root, 20).unwrap();
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/idx.db")).unwrap();
    index.refresh(&root, &Default::default(), &cancel).unwrap();
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("service.py");
    fs::write(&script,r#"import json,sys,pathlib
def location(row,name,mock=False):
    file=pathlib.Path('work_mock.go' if mock else 'work.go').absolute()
    col=file.read_text().splitlines()[row].index(name)
    return dict(uri=file.as_uri(),range={'start':{'line':row,'character':col}})
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in msg: continue
    if msg['method']=='initialize': result={'capabilities':{}}
    else:
        row=msg['params']['position']['line']
        if msg['method']=='textDocument/definition':
            result=location(8,'helper') if row in (8,9) else None
        elif row in (1,5):
            result=[location(1,'Task'),location(4,'Other'),location(5,'Worker'),location(1,'MockWorker',True),location(3,'AlsoTask',True),location(10,'Alias')]
        elif row in (8,9): result=[location(8,'helper')]
        elif row==4: result=[location(4,'Run'),location(2,'Run')]
        else: result=[location(2,'Run'),location(4,'Run'),location(6,'Run'),location(6,'Run'),location(2,'Run',True),location(3,'Run',True),location(11,'Stop')]
    data=json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
    let client = lsp::Client::new(
        [("go".into(), format!("python3 '{}'", script.display()))].into(),
        5,
    );
    for db in [None, Some(&index)] {
        for server in [None, Some(&client)] {
            let query = |row: usize, name: &str, intent| {
                let line = SOURCE.lines().nth(row).unwrap();
                let offset = Position {
                    row,
                    byte: line.find(name).unwrap() + 1,
                }
                .offset(SOURCE)
                .unwrap();
                resolve_with_server(
                    db,
                    Query {
                        source: &source,
                        text: SOURCE,
                        offset,
                        intent,
                        cancel: &cancel,
                    },
                    &files,
                    Default::default(),
                    server,
                )
                .unwrap()
            };
            let jump = |row, name| query(row, name, Intent::Implementations);
            for (row, name, dest, mock) in [
                (1, "Task", 5, 1),
                (2, "Run", 6, 2),
                (4, "Run", 6, 2),
                (7, "Run", 6, 2),
            ] {
                let r = jump(row, name);
                assert_eq!(r.targets.len(), 2, "{row}: {r:?}");
                for (target, (role, expected, text)) in r.targets.iter().zip([
                    (Role::Implementation, dest, SOURCE),
                    (Role::Mock, mock, MOCK),
                ]) {
                    assert_eq!(target.role, role);
                    assert_eq!(target.position.row, expected);
                    assert!(target.verify(text));
                    assert_eq!(
                        target.evidence == Evidence::LanguageServer,
                        server.is_some() && row != 4
                    );
                }
                if let Some(report) = r.server {
                    if row == 4 {
                        assert_eq!(report.phase, lsp::Phase::Empty);
                    } else {
                        assert!(report.detail.contains("匹配 2 处"), "{report:?}");
                    }
                }
            }
            for (row, name) in [(5, "Worker"), (6, "Run")] {
                let r = jump(row, name);
                assert!(
                    r.targets.iter().all(|t| t.role != Role::Interface
                        && (t.source != source || t.position.row != row)),
                    "{r:?}"
                );
                let r = query(row, name, Intent::Interfaces);
                assert_eq!(r.targets.len(), 3, "{r:?}");
                assert!(r.targets.iter().all(|t| t.role == Role::Interface));
            }
            let r = jump(9, "helper");
            assert_eq!(r.targets.len(), 1);
            assert_eq!(r.targets[0].position.row, 8);
            assert!(jump(8, "helper").targets.is_empty());
        }
    }
}

#[test]
fn embedded_interface_contributes_a_contract_but_not_a_method_body() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    let text = "package demo
type Service interface {
 Execute()
}
type Proxy struct { Service }
type Worker struct{}
func (w Worker) Execute() {}
func call(s Service, p Proxy) { s.Execute(); p.Execute() }
";
    fs::write(root.join("proxy.go"), text).unwrap();
    let id = SourceId::project(root, Path::new("proxy.go")).unwrap();
    let files = list_files(root, 32).unwrap();
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/idx.db")).unwrap();
    index.refresh(root, &Default::default(), &cancel).unwrap();
    for db in [None, Some(&index)] {
        for call in ["s.Execute", "p.Execute"] {
            let jump = |intent| {
                resolve_with_files(
                    db,
                    Query {
                        source: &id,
                        text,
                        offset: text.find(call).unwrap() + 2,
                        intent,
                        cancel: &cancel,
                    },
                    &files,
                )
                .unwrap()
            };
            let r = jump(Intent::Implementations);
            assert_eq!(r.targets.len(), 1, "{call}: {r:?}");
            assert_eq!(r.targets[0].position.row, 6, "{call}: {r:?}");
            let r = jump(Intent::Declaration);
            assert_eq!(r.targets.len(), 1);
            assert_eq!(r.targets[0].position.row, 2);
            assert_eq!(r.targets[0].role, Role::Interface);
        }
        let markers = go_markers(db, &id, text, &files, Default::default(), 4, &cancel).unwrap();
        assert!(markers[&1].hint.contains("Proxy"));
        assert_eq!(markers[&2].hint, "查看实现 Worker.Execute");
    }
}
