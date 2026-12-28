use alula_code::{navigation::*, *};
use std::{fs, path::Path, sync::atomic::AtomicBool};

const ENTRY: &str = r#"from scoring.defaults import TOP_K as Limit
from scoring.base import Rule as Contract
def score(rule: Contract) -> int:
    return rule.calculate(Limit)
def other(rule):
    return rule.calculate(20)
"#;
const RULE: &str = r#"from abc import ABC, abstractmethod
class Rule(ABC):
    @abstractmethod
    def calculate(self, limit: int) -> int:
        raise NotImplementedError
class First(Rule):
    def calculate(self, limit: int) -> int:
        return 1
class Second(Rule):
    def calculate(self, limit: int) -> int:
        return 2
class AbstractAgain(Rule):
    @abstractmethod
    def calculate(self, limit: int) -> int: ...
class Missing(Rule):
    pass
"#;
const VALUES: &str = "TOP_K: int = 7\nweight = 0.5\nLEFT, RIGHT = 1, 2\nclass Other:\n    IGNORE = 3\ndef f():\n    LOCAL = 4\n";

fn fixture() -> (tempfile::TempDir, SymbolIndex) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    assert!(
        std::process::Command::new("git")
            .current_dir(dir)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    for (path, text) in [
        ("service/ml/scoring/main.py", ENTRY),
        ("service/ml/scoring/defaults.py", VALUES),
        ("service/ml/scoring/base.py", RULE),
        (
            "service/ml/scoring/child.py",
            "from .base import Rule as Parent\nclass Child(Parent):\n    def calculate(self, limit): return 3\n",
        ),
        (
            "service/ml/scoring/plain.py",
            "class Rule: pass\nclass Foreign(Rule):\n    def calculate(self, limit): return 9\n",
        ),
        ("scoring/defaults.py", "TOP_K = 9999\n"),
        ("other.rs", "fn independent() {}\n"),
    ] {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), text).unwrap();
    }
    let mut writer = SymbolIndex::open(&dir.join(".git/symbols.db")).unwrap();
    writer
        .refresh(dir, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    (tmp, writer)
}

#[test]
fn nested_module_values_and_annotated_calls_share_verified_positions() {
    let (tmp, index) = fixture();
    let files = list_files(tmp.path(), 100).unwrap();
    let source = SourceId::project(tmp.path(), Path::new("service/ml/scoring/main.py")).unwrap();
    let base = SourceId::project(tmp.path(), Path::new("service/ml/scoring/base.py")).unwrap();
    let values =
        SourceId::project(tmp.path(), Path::new("service/ml/scoring/defaults.py")).unwrap();
    let cancel = AtomicBool::new(false);
    for db in [None, Some(&index)] {
        let query = |source, text, offset, intent| {
            resolve_with_files(
                db,
                Query {
                    source,
                    text,
                    offset,
                    intent,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap()
        };
        let constant = query(
            &source,
            ENTRY,
            ENTRY.rfind("Limit").unwrap(),
            Intent::Declaration,
        );
        assert_eq!(constant.targets.len(), 1, "{constant:?}");
        assert_eq!(constant.targets[0].source, values);
        assert_eq!(constant.targets[0].position.byte, 0);
        let declared = query(
            &source,
            ENTRY,
            ENTRY.find("calculate").unwrap(),
            Intent::Declaration,
        );
        assert_eq!(declared.targets.len(), 1, "{declared:?}");
        assert_eq!(declared.targets[0].source, base);
        assert_eq!(declared.targets[0].position.row, 3);
        for (id, text, at) in [
            (&source, ENTRY, ENTRY.find("calculate").unwrap()),
            (&base, RULE, RULE.find("calculate").unwrap()),
        ] {
            let implementations = query(id, text, at, Intent::Implementations);
            assert_eq!(implementations.targets.len(), 3, "{implementations:?}");
            for t in &implementations.targets {
                let text = t.source.read(4096).unwrap();
                assert!(t.verify(&text));
                assert!(text[t.position.offset(&text).unwrap()..].starts_with("calculate("));
                assert_eq!(t.role, Role::Implementation);
            }
            assert_eq!(
                implementations.method_labels.get(&0).unwrap(),
                "First.calculate"
            );
            assert_eq!(
                implementations.method_labels.get(&1).unwrap(),
                "Second.calculate"
            );
            assert_eq!(
                implementations.method_labels.get(&2).unwrap(),
                "Child.calculate"
            );
        }
        for body in [
            "from scoring import base\nrule: base.Rule\nrule.calculate(1)",
            "from .base import Rule\nrule: Rule | None\nrule.calculate(1)",
            "from scoring.base import Rule\ndef score(rule: 'Rule'):\n    rule.calculate(1)",
        ] {
            let hits = query(
                &source,
                body,
                body.find("calculate").unwrap(),
                Intent::Implementations,
            );
            assert_eq!(hits.targets.len(), 3, "{body}: {hits:?}");
        }
        let inherited = "from scoring.base import First\nclass Inherited(First): pass\nitem = Inherited()\nitem.calculate(1)";
        let concrete = query(
            &source,
            inherited,
            inherited.find("calculate").unwrap(),
            Intent::Implementations,
        );
        assert_eq!(concrete.targets.len(), 1, "{concrete:?}");
        assert_eq!(concrete.targets[0].source, base);
        assert_eq!(concrete.targets[0].position.row, 6);
        let via_name = query(
            &source,
            ENTRY,
            ENTRY.rfind("calculate").unwrap(),
            Intent::Declaration,
        );
        assert!(
            via_name
                .method_labels
                .values()
                .any(|name| name == "First.calculate")
        );
        let unknown = query(
            &source,
            ENTRY,
            ENTRY.rfind("calculate").unwrap(),
            Intent::Implementations,
        );
        assert!(unknown.targets.is_empty(), "{unknown:?}");
        let classes = query(
            &base,
            RULE,
            RULE.find("Rule").unwrap(),
            Intent::Implementations,
        );
        assert_eq!(classes.targets.len(), 3, "{classes:?}");
    }
    let items = outline_items(&values, VALUES.into(), &cancel).unwrap();
    for (name, kind) in [
        ("TOP_K", OutlineKind::Constant),
        ("weight", OutlineKind::Variable),
        ("LEFT", OutlineKind::Constant),
        ("RIGHT", OutlineKind::Constant),
    ] {
        assert!(
            items.iter().any(|i| i.label == name && i.kind == kind),
            "{items:?}"
        );
    }
    for name in ["IGNORE", "LOCAL"] {
        assert!(
            index
                .find(name, Some(SymbolKind::Definition), 100)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn python_index_upgrade_is_selective_and_idempotent() {
    let (tmp, index) = fixture();
    drop(index);
    let root = tmp.path();
    let path = root.join(".git/symbols.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA user_version=7; UPDATE symbol SET kind=1 WHERE name='TOP_K';")
        .unwrap();
    assert!(open_index(&path, root).is_err());
    let mut writer = SymbolIndex::open(&path).unwrap();
    let opts = SearchOptions::default();
    let cancel = AtomicBool::new(false);
    assert_eq!(writer.refresh(root, &opts, &cancel).unwrap().indexed, 6);
    assert_eq!(
        writer.refresh(root, &opts, &cancel).unwrap(),
        IndexUpdate::default()
    );
    let reader = open_index(&path, root).unwrap();
    assert_eq!(
        reader
            .find("TOP_K", Some(SymbolKind::Definition), 10)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn outline_constructors_and_namespaces_keep_source_identity() {
    let tmp = tempfile::tempdir().unwrap();
    for (path, text, label, kind, parent) in [
        (
            "Invoice.java",
            "class Invoice { public Invoice(int total) {} }",
            "Invoice(total)",
            OutlineKind::Method,
            Some(0),
        ),
        (
            "Note.php",
            "<?php namespace Service\\Notes; class Note {}",
            "Service\\Notes",
            OutlineKind::Namespace,
            None,
        ),
    ] {
        let source = SourceId::project(tmp.path(), Path::new(path)).unwrap();
        let outline = outline_items(&source, text.into(), &AtomicBool::new(false)).unwrap();
        let item = outline
            .iter()
            .find(|i| i.label == label)
            .unwrap_or_else(|| panic!("{outline:?}"));
        assert_eq!(item.kind, kind);
        assert_eq!(item.parent, parent);
        assert!(item.target.verify(text));
    }
}

#[test]
fn class_labels_reuse_original_method_offsets_across_languages() {
    let tmp = tempfile::tempdir().unwrap();
    for (file, text) in [
        (
            "Types.java",
            "package api;\ninterface Contract { int value(); }\nclass First implements Contract { public int value() { return 1; } }\nclass Second implements Contract { public int value() { return 2; } }\n",
        ),
        (
            "Types.php",
            "<?php namespace Api;\ninterface Contract { function value(); }\nclass First implements Contract { public function value() { return 1; } }\nclass Second implements Contract { public function value() { return 2; } }\n",
        ),
    ] {
        fs::write(tmp.path().join(file), text).unwrap();
        let source = SourceId::project(tmp.path(), Path::new(file)).unwrap();
        let hits = resolve_with_files(
            None,
            Query {
                source: &source,
                text,
                offset: text.find("value").unwrap(),
                intent: Intent::Implementations,
                cancel: &AtomicBool::new(false),
            },
            &[file.into()],
        )
        .unwrap();
        assert_eq!(hits.targets.len(), 2, "{file} {hits:?}");
        for (i, name) in ["First.value", "Second.value"].into_iter().enumerate() {
            assert_eq!(hits.method_labels[&i], name);
            assert!(text[hits.targets[i].position.offset(text).unwrap()..].starts_with("value("));
        }
    }
}

#[test]
fn outline_shows_field_ownership_and_method_parameters_once() {
    let dir = tempfile::tempdir().unwrap();
    for (file, text, label, kind) in [
        (
            "Order.java",
            "class Order { private String title; private final int code=4; private static final int COUNT=3; }",
            "title",
            OutlineKind::Field,
        ),
        (
            "Notifier.php",
            "<?php class Notifier { public function send(string $to, ...$messages) {} }",
            "send($to, $messages)",
            OutlineKind::Method,
        ),
        (
            "notify.py",
            "class Notifier:\n    def send(self, to: str, extra: int = 0): pass",
            "send(self, to, extra)",
            OutlineKind::Method,
        ),
    ] {
        let source = SourceId::project(dir.path(), Path::new(file)).unwrap();
        let cancel = AtomicBool::new(false);
        let items = outline_items(&source, text.into(), &cancel).unwrap();
        assert!(
            items.iter().any(|i| i.label == label
                && i.kind == kind
                && i.parent == Some(0)
                && i.target.verify(text)),
            "{items:?}"
        );
        if file.ends_with(".php") {
            assert_eq!(items.len(), 2, "{items:?}");
            for name in ["$to", "$messages"] {
                assert!(
                    document_symbols(source.path(), text, &cancel)
                        .unwrap()
                        .iter()
                        .any(|s| s.name == name && s.kind == SymbolKind::Definition)
                );
            }
        }
        if file.ends_with(".java") {
            assert!(
                items
                    .iter()
                    .any(|i| i.label == "code" && i.kind == OutlineKind::Field)
            );
            assert!(
                items
                    .iter()
                    .any(|i| i.label == "COUNT" && i.kind == OutlineKind::Constant)
            );
        }
    }
}
