use alula_code::{SearchOptions, SymbolIndex, list_files, navigation::*};
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

#[test]
fn thrift_declarations_and_references_follow_the_direct_include() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };
    git(&["init", "-q"]);
    let api = "api/main.thrift";
    let model = "common/model.thrift";
    let types = "struct /* 数据 */ Item {}\nenum Mode { FAST = 1 }\nservice Base {}\n";
    let client = r#"include "../common/model.thrift"
struct Item {}
struct Batch {
  1: Item local
  2: /* 数据 */ list<model.Item> remote
  3: model.Mode mode = model.Mode.FAST
}
service Worker extends model.Base {}
"#;
    for (path, text) in [
        (model, types),
        (api, client),
        ("other/model.thrift", types),
        (
            "other/main.thrift",
            "include 'model.thrift'\ntypedef model.Item Alias",
        ),
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), text).unwrap();
    }
    fs::write(tmp.path().join("outside.thrift"), types).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../common/model.thrift", root.join("api/link.thrift")).unwrap();
    git(&["add", "."]);
    let status = git(&["status", "--porcelain"]);
    let files = list_files(&root, 50).unwrap();
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/symbols.db")).unwrap();
    index
        .refresh(&root, &SearchOptions::default(), &cancel)
        .unwrap();
    for db in [None, Some(&index)] {
        let query = |file: &str, text: &str, offset| {
            resolve_with_files(
                db,
                Query {
                    source: &SourceId::project(&root, Path::new(file)).unwrap(),
                    text,
                    offset,
                    intent: Intent::Smart,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap()
        };
        for (file, body, name, usage) in [
            (api, client, "Item", "Item local"),
            (model, types, "Item", "Item> remote"),
            (model, types, "Base", "Base"),
            (model, types, "FAST", "FAST"),
        ] {
            let definition = body.find(name).unwrap();
            let reference = client.find(usage).unwrap();
            for (result, intent, path, text, offset) in [
                (
                    query(api, client, reference),
                    Intent::Declaration,
                    file,
                    body,
                    definition,
                ),
                (
                    query(file, body, definition),
                    Intent::References,
                    api,
                    client,
                    reference,
                ),
            ] {
                assert_eq!(result.intent, intent, "{usage}");
                assert_eq!(result.targets.len(), 1, "{usage} {result:?}");
                let target = &result.targets[0];
                assert_eq!(target.source.git_path(), Some(Path::new(path)));
                assert_eq!(target.position.offset(text), Some(offset));
                assert!(target.verify(text));
            }
        }
        let result = query(api, client, client.find("model.thrift").unwrap());
        assert_eq!(result.targets.len(), 1, "{result:?}");
        let target = &result.targets[0];
        assert_eq!(target.source.git_path(), Some(Path::new(model)));
        assert_eq!(target.position, Position::default());
        assert!(target.verify(types));

        let conflict = "include '../common/model.thrift'\ninclude '../other/model.thrift'\ntypedef model.Item Alias";
        assert!(
            query(api, conflict, conflict.find("Item").unwrap())
                .targets
                .is_empty()
        );
        for (path, prefix) in [
            ("../../outside.thrift", "outside"),
            ("missing.thrift", "missing"),
            #[cfg(unix)]
            ("link.thrift", "link"),
        ] {
            let text = format!("include '{path}'\ntypedef {prefix}.Item Alias");
            let result = query(api, &text, text.find("Item").unwrap());
            assert!(result.targets.is_empty(), "{path} {result:?}");
        }
    }
    assert_eq!(git(&["status", "--porcelain"]), status);
}

#[test]
fn thrift_qualifiers_distinguish_constants_enum_values_and_file_links() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = Path::new("shared.thrift");
    let shared = "enum A { OK = 1 }\nenum B { OK = 2 }\nconst i32 OK = 3";
    fs::write(root.join(path), shared).unwrap();
    let source = SourceId::project(root, Path::new("api.thrift")).unwrap();
    let text = r#"include './shared.thrift'
enum B { OK = 4 }
const B local = B.OK
const shared.B remote = shared.B.OK
const i32 code = shared.OK
const string label = "shared.OK"
"#;
    let query = |offset| {
        resolve(
            None,
            Query {
                source: &source,
                text,
                offset,
                intent: Intent::Smart,
                cancel: &AtomicBool::new(false),
            },
        )
    };
    for (usage, delta, file, at) in [
        ("./shared", 1, path, 0),
        ("shared.B remote", 2, path, 0),
        ("B.OK", 2, source.path(), text.find("OK = 4").unwrap()),
        ("shared.B.OK", 7, path, shared.find("B {").unwrap()),
        ("shared.B.OK", 9, path, shared.find("OK = 2").unwrap()),
        ("shared.OK", 7, path, shared.find("OK = 3").unwrap()),
    ] {
        let result = query(text.find(usage).unwrap() + delta).unwrap();
        assert_eq!(result.targets.len(), 1, "{usage}: {result:?}");
        let target = &result.targets[0];
        let body = if file == path { shared } else { text };
        assert_eq!(target.source.path(), file);
        assert_eq!(target.position.offset(body), Some(at));
        assert!(target.verify(body));
    }
    assert!(query(text.rfind("OK").unwrap()).is_err());
}

#[test]
fn thrift_reference_budget_counts_files_and_rejects_stale_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let schema = "struct Entry {}";
    let path = Path::new("schema.thrift");
    let source = SourceId::project(&root, path).unwrap();
    fs::write(root.join(path), schema).unwrap();
    let other: String = (0..2100).map(|i| format!("typedef Entry E{i}\n")).collect();
    fs::write(root.join("a.thrift"), format!("struct Entry {{}}\n{other}")).unwrap();
    // Unrelated types with the same name must not exhaust the document budget.
    for i in 0..200 {
        fs::write(
            root.join(format!("other{i}.thrift")),
            "struct Entry {}\ntypedef Entry Alias",
        )
        .unwrap();
    }
    let consumer = "include 'schema.thrift'\ntypedef schema.Entry Alias";
    fs::write(root.join("z.thrift"), consumer).unwrap();
    let cancel = AtomicBool::new(false);
    let files = list_files(&root, 300).unwrap();
    let mut index = SymbolIndex::open(&tmp.path().join("index.sqlite")).unwrap();
    index
        .refresh(&root, &SearchOptions::default(), &cancel)
        .unwrap();
    let references = |db| {
        resolve_with_files(
            db,
            Query {
                source: &source,
                text: schema,
                offset: schema.find("Entry").unwrap(),
                intent: Intent::References,
                cancel: &cancel,
            },
            &files,
        )
        .unwrap()
    };
    for db in [None, Some(&index)] {
        let result = references(db);
        assert_eq!(result.targets.len(), 1, "{result:?}");
        assert_eq!(result.targets[0].source.path(), Path::new("z.thrift"));
        assert!(!result.truncated);
    }
    fs::write(root.join("z.thrift"), consumer.replace("schema", "a")).unwrap();
    let stale = references(Some(&index));
    assert!(stale.targets.is_empty() && stale.truncated);
}

#[test]
fn thrift_uses_the_complete_include_stem_before_an_enum_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = SourceId::project(root, Path::new("api.thrift")).unwrap();
    let path = Path::new("shared.v2.thrift");
    let text = "include 'shared.thrift'\ninclude 'shared.v2.thrift'\ntypedef shared.v2.Item Alias\nconst shared.v2.Color shade = shared.v2.Color.BLUE";
    let types = "struct Item {}\nenum Color { BLUE = 1 }";
    fs::write(root.join(path), types).unwrap();
    fs::write(root.join("shared.thrift"), "enum v2 { Item = 1 }").unwrap();
    for name in ["Item", "Color", "BLUE"] {
        let result = resolve(
            None,
            Query {
                source: &source,
                text,
                offset: text.rfind(name).unwrap(),
                intent: Intent::Smart,
                cancel: &AtomicBool::new(false),
            },
        )
        .unwrap();
        assert_eq!(result.targets.len(), 1, "{name}: {result:?}");
        let target = &result.targets[0];
        assert_eq!(target.source.path(), path);
        assert_eq!(target.position.offset(types), types.find(name));
    }
}
