use alula_code::{navigation::*, *};
use std::{fs, path::Path, sync::atomic::AtomicBool};
const MAIN: &str = r#"package service
import (
    d "orchard/domain"
    m "other.org/money"
)
type Service struct { store d.Store }
func (s *Service) Quote(id string) {
    s.store.Find(id)
    m.NewPrice(5)
}
"#;
fn repo() -> (tempfile::TempDir, SymbolIndex) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let status = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success());
    for (path, text) in [
        (
            "go.mod",
            "module orchard\nrequire other.org/money v1.1.0\nreplace other.org/money => ./modules/money\n",
        ),
        ("service/order.go", MAIN),
        (
            "domain/types.go",
            "package domain\ntype Order struct{}\ntype Store interface { Find(id string) (Order,error); Close() error }\n",
        ),
        (
            "storage/mysql.go",
            "package storage\nimport dom \"orchard/domain\"\ntype MySQL struct{}\nfunc (m *MySQL) Find(key string) (dom.Order,error) { panic(0) }\n",
        ),
        (
            "storage/close.go",
            "package storage\nfunc (m *MySQL) Close() error {return nil}\n",
        ),
        (
            "storage/partial.go",
            "package storage\nimport \"orchard/domain\"\ntype Partial struct{}\nfunc (m *Partial) Find(key string) (domain.Order,error) {panic(0)}\n",
        ),
        (
            "storage/wrong.go",
            "package storage\nimport \"orchard/domain\"\ntype Bad struct{}\nfunc (m *Bad) Find(key int) (domain.Order,error) {panic(0)}\nfunc (m *Bad) Close() error {return nil}\n",
        ),
        ("modules/money/go.mod", "module other.org/money\n"),
        (
            "modules/money/price.go",
            "package money\nfunc NewPrice(n int) int{return n}\n",
        ),
        (
            "unrelated.go",
            "package other\nfunc NewPrice(n int){}\nfunc Hello(){}\n",
        ),
        ("main.ts", "export function Hello(s: string) {return s}\n"),
        ("main.tsx", "const page = <p>{Hello('好')}</p>\n"),
        ("main.jsx", "export function Greet() {return <div/>}\n"),
        ("caller.mjs", "Greet()\n"),
        ("lib.py", "def Hello():\n    pass\n"),
        ("cli.py", "print('好'); Hello()\n# Hello\n"),
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), text).unwrap()
    }
    let mut index = SymbolIndex::open(&root.join(".git/cache.sqlite")).unwrap();
    index
        .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    (tmp, index)
}
fn lookup(id: &SourceId, index: &SymbolIndex, name: &str, intent: Intent) -> Resolution {
    let text = id.read(8192).unwrap();
    resolve(
        Some(index),
        Query {
            source: id,
            text: &text,
            offset: text.find(name).unwrap() + 1,
            intent,
            cancel: &AtomicBool::new(false),
        },
    )
    .unwrap()
}
#[test]
fn go_candidate_roles_use_the_declaration_at_each_position() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let text = "package other\ntype Logger interface {\n WriteLine(msg string)\n}\ntype Disk struct{}\nfunc (d Disk) WriteLine(msg string) { /* interface */ }\nfunc dispatch(){ unknown.WriteLine(\"msg\") }\n";
    fs::write(root.join("roles.go"), text).unwrap();
    index
        .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    let source = SourceId::project(root, Path::new("roles.go")).unwrap();
    let result = resolve(
        Some(&index),
        Query {
            source: &source,
            text,
            offset: text.rfind("WriteLine").unwrap(),
            intent: Intent::Declaration,
            cancel: &AtomicBool::new(false),
        },
    )
    .unwrap();
    assert_eq!(result.targets.len(), 2, "{result:?}");
    assert!(!result.verified_jump());
    for (target, (role, row)) in result
        .targets
        .iter()
        .zip([(Role::Interface, 2), (Role::Implementation, 5)])
    {
        assert_eq!(target.position.row, row);
        assert_eq!(target.role, role, "{target:?}");
        assert!(target.verify(text));
        assert_eq!(target.evidence, Evidence::Spelling);
    }
}

#[test]
fn go_receiver_interface_method_set_and_import_alias() {
    let (tmp, index) = repo();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let def = lookup(&id, &index, "Find", Intent::Smart);
    assert_eq!(def.targets.len(), 1, "{def:?}");
    assert_eq!(def.targets[0].source.path(), Path::new("domain/types.go"));
    for name in ["Store", "Find"] {
        let r = lookup(&id, &index, name, Intent::Implementations);
        assert_eq!(r.targets.len(), 1, "{r:?}");
        assert_eq!(r.targets[0].evidence, Evidence::MethodSet);
        assert_eq!(r.targets[0].source.path(), Path::new("storage/mysql.go"));
        assert!(r.targets[0].line.contains("MySQL"))
    }
}
#[test]
fn dependency_is_read_only_and_reverse_references_honor_import() {
    let (tmp, index) = repo();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let r = lookup(&id, &index, "NewPrice", Intent::Smart);
    assert_eq!(r.targets.len(), 1, "{r:?}");
    let dep = &r.targets[0].source;
    assert!(dep.git_path().is_none());
    assert!(dep.display().starts_with("other.org/money@local"));
    let refs = lookup(dep, &index, "NewPrice", Intent::Smart);
    assert_eq!(refs.targets.len(), 1, "{refs:?}");
    assert_eq!(refs.targets[0].source, id);
    assert!(!r.targets[0].verify("changed"));
}
#[test]
fn language_families_and_coordinates() {
    let (tmp, index) = repo();
    for (file, name, dest) in [
        ("main.tsx", "Hello", "main.ts"),
        ("caller.mjs", "Greet", "main.jsx"),
        ("cli.py", "Hello", "lib.py"),
    ] {
        let id = SourceId::project(tmp.path(), Path::new(file)).unwrap();
        let r = lookup(&id, &index, name, Intent::Declaration);
        assert_eq!(r.targets.len(), 1, "{r:?}");
        let t = &r.targets[0];
        assert_eq!(t.source.path(), Path::new(dest));
        let refs = lookup(&t.source, &index, name, Intent::Smart);
        assert_eq!(refs.targets.len(), 1, "{refs:?}");
        assert_eq!(refs.targets[0].source, id);
    }
    let text = "a\r\n你好😀.Foo";
    let pos = Position::from_search(text, 2, 5).unwrap();
    assert_eq!(pos, Position::at(text, text.find("Foo").unwrap()).unwrap());
    assert_eq!(pos.offset(text), text.find("Foo"));
    assert_eq!(Position::at(text, 4), None);
    assert!(SourceId::project(tmp.path(), Path::new("../secret")).is_err());
    let other = tempfile::tempdir().unwrap();
    assert!(open_index(&tmp.path().join(".git/cache.sqlite"), other.path()).is_err());
    assert!(
        resolve(
            Some(&index),
            Query {
                source: &SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap(),
                text: MAIN,
                offset: MAIN.find("Find").unwrap(),
                intent: Intent::Smart,
                cancel: &AtomicBool::new(true)
            }
        )
        .is_err()
    );
}

#[test]
fn explicit_aliases_ignore_same_named_declarations_without_index() {
    let tmp = tempfile::tempdir().unwrap();
    for (caller, text, target, body) in [
        (
            "src/run.ts",
            "import { total as due } from '../domain/price'\ndue(1)\n",
            "domain/price.ts",
            "export function total(n: number) {return n}\n",
        ),
        (
            "src/run.py",
            "from .price import total as due\ndue(1)\n",
            "src/price.py",
            "def total(n): return n\n",
        ),
    ] {
        std::fs::create_dir_all(tmp.path().join(target).parent().unwrap()).unwrap();
        std::fs::write(tmp.path().join(target), body).unwrap();
        let id = SourceId::project(tmp.path(), Path::new(caller)).unwrap();
        let r = resolve(
            None,
            Query {
                source: &id,
                text,
                offset: text.rfind("due").unwrap(),
                intent: Intent::Declaration,
                cancel: &AtomicBool::new(false),
            },
        )
        .unwrap();
        assert_eq!(r.targets.len(), 1, "{r:?}");
        assert_eq!(r.targets[0].source.path(), Path::new(target));
        assert_eq!(r.targets[0].evidence, Evidence::Package)
    }
}
#[test]
fn workspace_modules_and_untrusted_replacements() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for (path, text) in [
        ("go.work", "go 1.22\nuse (\n ./service\n ./shared\n)\n"),
        (
            "service/go.mod",
            "module a.org/service\nreplace a.org/bad => ../../outside\n",
        ),
        ("shared/go.mod", "module a.org/shared\n"),
        ("shared/cost/price.go", "package cost\nfunc Price() {}\n"),
    ] {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), text).unwrap()
    }
    let id = SourceId::project(dir, Path::new("service/main.go")).unwrap();
    let find = |import: &str| {
        let text = format!("package service\nimport p \"{import}\"\nfunc run(){{p.Price()}}\n");
        resolve(
            None,
            Query {
                source: &id,
                text: &text,
                offset: text.find("Price").unwrap() + 1,
                intent: Intent::Declaration,
                cancel: &AtomicBool::new(false),
            },
        )
    };
    let r = find("a.org/shared/cost").unwrap();
    assert_eq!(
        r.targets[0].source.path(),
        Path::new("shared/cost/price.go")
    );
    assert!(find("a.org/bad").is_err());
}

#[test]
fn go_declaration_cache_observes_same_length_method_replacement() {
    let (tmp, index) = repo();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let implementations = || lookup(&id, &index, "Find", Intent::Implementations).targets;
    let original = implementations();
    assert_eq!(original.len(), 1);
    assert_eq!(implementations(), original);
    let path = tmp.path().join("storage/mysql.go");
    let before = fs::read_to_string(&path).unwrap();
    fs::write(&path, before.replace(" Find(", " Seek(")).unwrap();
    assert!(implementations().is_empty());
    fs::write(&path, before).unwrap();
    assert_eq!(implementations(), original);
}

#[test]
fn cold_and_warm_implementations_agree_and_stale_rows_do_not_jump() {
    let (tmp, index) = repo();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let cold = resolve_with_files(
        None,
        Query {
            source: &id,
            text: MAIN,
            offset: MAIN.find("Find").unwrap(),
            intent: Intent::Implementations,
            cancel: &AtomicBool::new(false),
        },
        &list_files(tmp.path(), 100).unwrap(),
    )
    .unwrap();
    assert_eq!(cold.targets.len(), 1);
    assert_eq!(
        cold.targets,
        lookup(&id, &index, "Find", Intent::Implementations).targets
    );
    let other = tempfile::tempdir().unwrap();
    let bad = SourceId::project(other.path(), Path::new("service/order.go")).unwrap();
    assert!(
        resolve(
            Some(&index),
            Query {
                source: &bad,
                text: MAIN,
                offset: MAIN.find("Find").unwrap(),
                intent: Intent::Implementations,
                cancel: &AtomicBool::new(false)
            }
        )
        .is_err()
    );
    fs::write(
        tmp.path().join("lib.py"),
        "#   Hello() no longer a declaration\n",
    )
    .unwrap();
    let caller = SourceId::project(tmp.path(), Path::new("cli.py")).unwrap();
    let stale = lookup(&caller, &index, "Hello", Intent::Declaration);
    assert!(stale.truncated && stale.targets.is_empty());
}

#[test]
fn local_embedded_interfaces_require_every_method() {
    let (tmp, index) = repo();
    fs::write(tmp.path().join("domain/types.go"),"package domain\ntype Order struct{}\ntype Closer interface { Close() error }\ntype Store interface { Closer; Find(id string) (Order, error) }\n").unwrap();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let r = lookup(&id, &index, "Store", Intent::Implementations);
    assert_eq!(r.targets.len(), 1, "{r:?}");
    assert_eq!(r.targets[0].source.path(), Path::new("storage/mysql.go"));
}

#[test]
fn outline_and_bookmarks_follow_source_identity() {
    let root = tempfile::tempdir().unwrap();
    let id = SourceId::project(root.path(), Path::new("a.py")).unwrap();
    let text = "def 实例():\n    pass\n";
    let found = outline(&id, text.into(), &AtomicBool::new(false)).unwrap();
    assert_eq!(found.targets.len(), 1);
    let pos = Position { row: 0, byte: 4 };
    let digest = line_digest("def 实例():");
    let shifted = format!("\n{text}");
    assert_eq!(
        restore_line(id.clone(), &shifted, pos, digest)
            .unwrap()
            .position
            .row,
        1
    );
    assert!(restore_line(id.clone(), &format!("{shifted}{text}"), pos, digest).is_err());
    assert!(restore_line(id, "pass", pos, digest).is_err());
}

#[test]
fn embedded_imports_follow_declaring_module_and_keep_full_contract() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    fs::create_dir(root.join("contract")).unwrap();
    fs::write(root.join("contract/lookup.go"), "package contract\ntype Order struct{}\ntype Lookup interface { Find(id string) (Order, error) }\n").unwrap();
    fs::write(root.join("domain/types.go"), "package domain\nimport c \"orchard/contract\"\ntype Store interface { c.Lookup; Close() error }\n").unwrap();
    for name in ["mysql", "partial"] {
        let path = root.join(format!("storage/{name}.go"));
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace(
                "import \"orchard/domain\"",
                "import domain \"orchard/contract\"",
            )
            .replace("orchard/domain", "orchard/contract");
        fs::write(path, text).unwrap();
    }
    index
        .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    let id = SourceId::project(root, Path::new("service/order.go")).unwrap();
    let declaration = lookup(&id, &index, "Find", Intent::Declaration);
    assert_eq!(declaration.targets.len(), 1, "{declaration:?}");
    assert_eq!(
        declaration.targets[0].source.path(),
        Path::new("contract/lookup.go")
    );
    for name in ["Find", "Store"] {
        let found = lookup(&id, &index, name, Intent::Implementations);
        assert_eq!(found.targets.len(), 1, "{found:?}");
        assert_eq!(
            found.targets[0].source.path(),
            Path::new("storage/mysql.go")
        );
    }
}

#[test]
fn cold_query_finds_methods_after_hundreds_of_unrelated_files() {
    let (tmp, _) = repo();
    let root = tmp.path();
    let id = SourceId::project(root, Path::new("service/order.go")).unwrap();
    let mut files = vec![];
    fs::create_dir(root.join("extras")).unwrap();
    for n in 0..210 {
        let path = format!("extras/e{n}.go");
        fs::write(root.join(&path), "package extras\n").unwrap();
        files.push(path.into());
    }
    files.push("storage/mysql.go".into());
    files.push("storage/close.go".into());
    let result = resolve_with_files(
        None,
        Query {
            source: &id,
            text: MAIN,
            offset: MAIN.find("Find").unwrap(),
            intent: Intent::Implementations,
            cancel: &AtomicBool::new(false),
        },
        &files,
    )
    .unwrap();
    assert!(!result.truncated);
    assert_eq!(result.targets.len(), 1, "{result:?}");
    assert_eq!(
        result.targets[0].source.path(),
        Path::new("storage/mysql.go")
    );
}

#[test]
fn go_follows_factory_tuple_and_chained_receivers_without_spelling_fallback() {
    let (tmp, index) = repo();
    let root = tmp.path();
    fs::write(
        root.join("domain/factory.go"),
        r#"package domain
type Registry struct {}
func NewRegistry() *Registry { panic(0) }
func (r *Registry) Open() (n int, s Store, err error) { panic(0) }
func (r *Registry) Current() Store { panic(0) }
"#,
    )
    .unwrap();
    let id = SourceId::project(root, Path::new("service/view.go")).unwrap();
    for body in [
        "d.NewRegistry().Current().Find(id)",
        "reg := d.NewRegistry(); _, store, _ := reg.Open(); store.Find(id)",
        "reg := d.NewRegistry(); var store = reg.Current(); store.Find(id)",
    ] {
        let text = format!(
            "package service\nimport d \"orchard/domain\"\nfunc handle(id string) {{ {body} }}"
        );
        for intent in [Intent::Declaration, Intent::Implementations] {
            let result = resolve(
                Some(&index),
                Query {
                    source: &id,
                    text: &text,
                    offset: text.find("Find").unwrap(),
                    intent,
                    cancel: &AtomicBool::new(false),
                },
            )
            .unwrap();
            assert_eq!(result.targets.len(), 1, "{body}: {result:?}");
            let expected = if intent == Intent::Declaration {
                "domain/types.go"
            } else {
                "storage/mysql.go"
            };
            assert_eq!(result.targets[0].source.path(), Path::new(expected));
        }
    }
}

#[test]
fn go_traces_indexed_and_ranged_values_through_generic_fields() {
    let (tmp, index) = repo();
    let root = tmp.path();
    fs::write(
        root.join("domain/group.go"),
        r#"package domain
type Group[T any] struct { All []T; Names map[string]T }
func (g Group[V]) First() V { return g.All[0] }
"#,
    )
    .unwrap();
    let id = SourceId::project(root, Path::new("service/indexed.go")).unwrap();
    for call in [
        "g.All[0].Find(id)",
        "g.Names[id].Find(id)",
        "g.First().Find(id)",
        "for _,q := range g.All { q.Find(id) }",
        "q := g.Names[id]; if false { q := unknown(); _ = q }; q.Find(id)",
    ] {
        let text = format!(
            "package service\nimport d \"orchard/domain\"\nfunc run(g d.Group[d.Store], id string) {{ {call} }}"
        );
        let r = resolve(
            Some(&index),
            Query {
                source: &id,
                text: &text,
                offset: text.find("Find").unwrap(),
                intent: Intent::Implementations,
                cancel: &AtomicBool::new(false),
            },
        )
        .unwrap_or_else(|e| panic!("{call}: {e}"));
        assert_eq!(r.targets.len(), 1, "{call}");
        assert_eq!(r.targets[0].source.path(), Path::new("storage/mysql.go"));
    }
}

#[test]
fn qualified_java_and_php_imports_reject_duplicate_class_names() {
    let (tmp, mut index) = repo();
    for (path, text) in [
        (
            "legacy/Bill.java",
            "package old.billing; public class Bill {}",
        ),
        (
            "current/Bill.java",
            "package shop.billing; public class Bill {}",
        ),
        (
            "new/Bill.php",
            r#"<?php namespace Shop\Billing; class Bill {}"#,
        ),
        ("old/Bill.php", r#"<?php namespace Other; class Bill {}"#),
    ] {
        let file = tmp.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    index
        .refresh(
            tmp.path(),
            &SearchOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
    let files = list_files(tmp.path(), 100).unwrap();
    for (path, text, name, expected) in [
        (
            "Entry.java",
            "import shop.billing.Bill;\nclass Entry { Bill b; }",
            "Bill",
            "current/Bill.java",
        ),
        (
            "entry.php",
            r#"<?php use Shop\Billing\Bill as Invoice; new Invoice();"#,
            "Invoice",
            "new/Bill.php",
        ),
        (
            "other.php",
            r#"<?php use Shop\Billing\Bill; new Bill();"#,
            "Bill",
            "new/Bill.php",
        ),
    ] {
        let id = SourceId::project(tmp.path(), Path::new(path)).unwrap();
        for db in [None, Some(&index)] {
            let r = resolve_with_files(
                db,
                Query {
                    source: &id,
                    text,
                    offset: text.rfind(name).unwrap(),
                    intent: Intent::Declaration,
                    cancel: &AtomicBool::new(false),
                },
                &files,
            )
            .unwrap();
            assert_eq!(r.targets.len(), 1, "{path}: {r:?}");
            assert_eq!(r.targets[0].source.path(), Path::new(expected));
            assert_eq!(r.targets[0].evidence, Evidence::Package);
        }
    }
}

#[test]
fn go_method_references_respect_receiver_shadowing_and_embedded_contracts() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let other = r#"package service
import d "orchard/domain"
type Printer struct{}
func (p Printer) Find(id int) {}
type Extra interface{ d.Store }
func Inspect(store d.Store, extra Extra, printer Printer) {
    store.Find("in")
    { store := printer; store.Find(9) }
    store.Find("out")
    extra.Find("embedded")
    printer.Find(12)
}
"#;
    fs::write(root.join("service/print.go"), other).unwrap();
    let cancel = AtomicBool::new(false);
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    let id = SourceId::project(root, Path::new("domain/types.go")).unwrap();
    let text = id.read(8192).unwrap();
    let files = list_files(root, 100).unwrap();
    for db in [None, Some(&index)] {
        let answer = resolve_with_files(
            db,
            Query {
                source: &id,
                text: &text,
                offset: text.find("Find").unwrap(),
                intent: Intent::Smart,
                cancel: &cancel,
            },
            &files,
        )
        .unwrap();
        let lines = answer
            .targets
            .iter()
            .map(|t| t.line.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "s.store.Find(id)",
                r#"store.Find("in")"#,
                r#"store.Find("out")"#,
                r#"extra.Find("embedded")"#
            ]
        );
        assert!(
            answer
                .targets
                .iter()
                .all(|t| t.evidence == Evidence::Package)
        );
        assert!(!answer.truncated);
    }
    let from = SourceId::project(root, Path::new("service/order.go")).unwrap();
    let from_call = lookup(&from, &index, "Find", Intent::References);
    assert_eq!(from_call.targets.len(), 3, "{from_call:?}");
}

#[test]
fn go_concrete_references_include_only_compatible_interface_calls() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let calls = r#"package service
import (
    api "orchard/domain"
    db "orchard/storage"
)
type Reader interface { api.Store }
type Writer interface { api.Store; Save() }
type Numeric interface { Find(int) (api.Order, error) }
func use(r Reader, w Writer, n Numeric, local *db.MySQL, other *db.Partial) {
    r.Find("embedded")
    w.Find("missing Save")
    n.Find(9)
    local.Find("direct")
    other.Find("unrelated")
    /* r.Find("comment") */
}
"#;
    fs::write(root.join("service/read.go"), calls).unwrap();
    let cancel = AtomicBool::new(false);
    index.refresh(root, &Default::default(), &cancel).unwrap();
    let files = list_files(root, 100).unwrap();
    for db in [None, Some(&index)] {
        let references = |path: &str, intent| {
            let source = SourceId::project(root, Path::new(path)).unwrap();
            let text = source.read(8192).unwrap();
            let answer = resolve_with_files(
                db,
                Query {
                    source: &source,
                    text: &text,
                    offset: text.find("Find").unwrap(),
                    intent,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap();
            assert_eq!(answer.intent, Intent::References);
            assert!(!answer.truncated);
            for target in &answer.targets {
                let text = target.source.read(8192).unwrap();
                assert!(target.verify(&text));
                assert!(text[target.position.offset(&text).unwrap()..].starts_with("Find"));
            }
            answer.targets
        };
        for intent in [Intent::Smart, Intent::References] {
            let hits = references("storage/mysql.go", intent);
            assert_eq!(
                hits.iter()
                    .map(|t| (t.line.as_str(), t.evidence))
                    .collect::<Vec<_>>(),
                [
                    ("s.store.Find(id)", Evidence::MethodSet),
                    (r#"r.Find("embedded")"#, Evidence::MethodSet),
                    (r#"local.Find("direct")"#, Evidence::Package),
                ]
            );
            let partial = references("storage/partial.go", intent);
            assert_eq!(partial.len(), 1, "{partial:?}");
            assert_eq!(partial[0].line, r#"other.Find("unrelated")"#);
            let wrong = references("storage/wrong.go", intent);
            assert_eq!(wrong.len(), 1, "{wrong:?}");
            assert_eq!(wrong[0].line, "n.Find(9)");
        }
    }
}

#[test]
fn concrete_promotion_resolves_by_depth_before_comparing_signatures() {
    let (root, mut index) = repo();
    let path = Path::new("promote/model.go");
    fs::create_dir(root.path().join("promote")).unwrap();
    let src = r#"package promote
type Runner interface { Perform() int; Stop() }
type Engine struct{}
func (*Engine) Perform() int { return 1 }
type Log struct{}
func (Log) Stop() {}
type Service struct { Engine; Log }
type Fast struct { *Engine; Log }
type Outer struct { Fast }
type Broken struct { Fast }
func (Broken) Perform(_ string) int { return 2 }
type Blocked struct { Fast; Perform string }
type Other struct { Engine; Log }
type Diamond struct { Other; Service }
type Cycle struct { *Cycle }
func Use(v Outer, d Diamond) { v.Perform(); d.Perform() }
"#;
    fs::write(root.path().join(path), src).unwrap();
    let cancel = AtomicBool::new(false);
    index
        .refresh(root.path(), &SearchOptions::default(), &cancel)
        .unwrap();
    let files = list_files(root.path(), 100).unwrap();
    let source = SourceId::project(root.path(), path).unwrap();
    for db in [None, Some(&index)] {
        let query = |name: &str, delta: usize, intent| {
            resolve_with_files(
                db,
                Query {
                    source: &source,
                    text: src,
                    offset: src.find(name).unwrap() + delta,
                    intent,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap()
        };
        let types = query("Runner", 0, Intent::Implementations);
        assert_eq!(types.targets.len(), 4, "{types:?}");
        for name in ["Service", "Fast", "Outer", "Other"] {
            let target = types
                .targets
                .iter()
                .find(|t| t.line.starts_with(&format!("type {name} ")))
                .unwrap();
            assert_eq!(
                target.evidence,
                if matches!(name, "Service" | "Other") {
                    Evidence::PromotedPointer
                } else {
                    Evidence::Promoted
                }
            );
        }
        let result = query("v.Perform", 2, Intent::Smart);
        assert_eq!(result.targets.len(), 1, "{result:?}");
        assert!(result.targets[0].line.contains("(*Engine)"));
        assert!(query("d.Perform", 2, Intent::Smart).targets.is_empty());
        let method = query("Perform", 1, Intent::Implementations);
        assert_eq!(method.targets.len(), 1, "{method:?}");
        assert!(method.targets[0].line.contains("(*Engine)"));
    }
}

#[test]
fn cold_query_preserves_limits_and_discovered_method_sets() {
    let (tmp, _) = repo();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let mut paths = vec!["storage/mysql.go".into(), "storage/close.go".into()];
    paths.resize(8200, "unrelated.go".into());
    let result = resolve_with_files(
        None,
        Query {
            source: &id,
            text: MAIN,
            offset: MAIN.find("Find").unwrap(),
            intent: Intent::Implementations,
            cancel: &AtomicBool::new(false),
        },
        &paths,
    )
    .unwrap();
    assert!(result.truncated);
    assert_eq!(result.targets.len(), 1);
}

#[test]
fn go_interface_references_include_complete_concrete_receivers_after_cold_scan() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    for n in 0..210 {
        fs::write(root.join(format!("a{n}.go")), "package filler\n").unwrap();
    }
    fs::write(
        root.join("storage/read_test.go"),
        r#"package storage
func NewDB() *MySQL { return nil }
func inspect(p Partial, b Bad) {
    var m = NewDB()
    m.Find("valid")
    p.Find("missing Close")
    b.Find(1)
    // m.Find("comment")
}
"#,
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    index.refresh(root, &Default::default(), &cancel).unwrap();
    let source = SourceId::project(root, Path::new("domain/types.go")).unwrap();
    let text = source.read(8192).unwrap();
    let files = list_files(root, 1024).unwrap();
    for db in [None, Some(&index)] {
        let r = resolve_with_files(
            db,
            Query {
                source: &source,
                text: &text,
                offset: text.find("Find").unwrap(),
                intent: Intent::Smart,
                cancel: &cancel,
            },
            &files,
        )
        .unwrap();
        assert_eq!(
            r.targets
                .iter()
                .map(|t| t.line.as_str())
                .collect::<Vec<_>>(),
            ["s.store.Find(id)", r#"m.Find("valid")"#]
        );
        assert!(!r.truncated);
        assert_eq!(r.targets[1].evidence, Evidence::MethodSet);
    }
}
#[test]
fn go_implementation_on_type_uses_its_import_but_preserves_interface_dispatch() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let src = Path::new("service/list.go");
    let text = r#"package service
import model "orchard/domain"
type Order struct{}
type Page[T any] struct { Rows []T }
func list(rows []model.Order, stores []model.Store) []*model.Order {
    _ = make([]model.Order, 0)
    _ = map[string]model.Order{}
    _ = Page[model.Order]{}
    _ = []Order{}
    return nil
}
"#;
    fs::write(root.join(src), text).unwrap();
    let cancel = AtomicBool::new(false);
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    let files = list_files(root, 100).unwrap();
    let id = SourceId::project(root, src).unwrap();
    for db in [None, Some(&index)] {
        let jump = |at, intent| {
            resolve_with_files(
                db,
                Query {
                    source: &id,
                    text,
                    offset: at,
                    intent,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap()
        };
        for (at, _) in text.match_indices("model.Order") {
            let at = at + "model.".len();
            let result = jump(at, Intent::Implementations);
            let def = jump(at, Intent::Smart);
            assert_eq!(result.targets, def.targets);
            let [target] = result.targets.as_slice() else {
                panic!("{result:?}")
            };
            assert_eq!(target.source.git_path(), Some(Path::new("domain/types.go")));
            assert_eq!(target.position, Position { row: 1, byte: 5 });
            assert!(!result.truncated);
        }
        for name in ["Order", "Page"] {
            let result = jump(text.rfind(name).unwrap(), Intent::Implementations);
            assert_eq!(result.targets.len(), 1, "{result:?}");
            assert_eq!(result.targets[0].source, id);
            assert_eq!(result.targets[0].position.offset(text), text.find(name));
        }
        let result = jump(text.find("Store").unwrap(), Intent::Implementations);
        assert_eq!(result.targets.len(), 1, "{result:?}");
        assert_eq!(
            result.targets[0].source.path(),
            Path::new("storage/mysql.go")
        );
        assert_eq!(result.targets[0].evidence, Evidence::MethodSet);
    }
}

#[test]
fn go_implementation_on_ordinary_call_opens_its_body() {
    let (tmp, index) = repo();
    let root = tmp.path();
    fs::write(
        root.join("service/other.go"),
        "package service\nfunc prepare(n int) (int,error) { return n,nil }\n",
    )
    .unwrap();
    fs::write(
        root.join("service/call.go"),
        "package service\nfunc f(){ var a int; var err error; a, err = prepare(7) }\n",
    )
    .unwrap();
    let source = SourceId::project(root, Path::new("service/call.go")).unwrap();
    let r = lookup(&source, &index, "prepare", Intent::Implementations);
    assert_eq!(r.intent, Intent::Declaration);
    assert_eq!(r.targets.len(), 1);
    assert_eq!(r.targets[0].source.path(), Path::new("service/other.go"));
    let caller = SourceId::project(root, Path::new("service/order.go")).unwrap();
    let r = lookup(&caller, &index, "NewPrice", Intent::Implementations);
    assert_eq!(r.targets.len(), 1);
    assert_eq!(r.targets[0].source.path(), Path::new("price.go"));
}

// Give the resolver a Finder-like environment without modifying the test runner's environment.
#[test]
fn go_desktop_local_packages() {
    if std::env::var_os("ALULA_GO_FIXTURE").is_none() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        fs::write(
            home.join("go-env"),
            format!("GOMODCACHE={}\n", home.join("my cache").display()),
        )
        .unwrap();
        for (p, v) in [
            ("sdk/go1.26.3/src/go.mod", "module std\n"),
            ("sdk/go1.19.13/src/go.mod", "module std\n"),
            ("sdk/go1.25.1/src/go.mod", "module std\n"),
            (
                "sdk/go1.25.1/src/fmt/fmt.go",
                "package fmt\nfunc Println(){}\n",
            ),
            (
                "my cache/acme.test/!data@v1.2.3/impl/data.go",
                "package impl\nfunc Calculate(){}\n",
            ),
            (
                "my cache/fork.test/dep@v1.7.0/api.go",
                "package dep\nfunc Run(){}\n",
            ),
            (
                "my cache/acme.test/!data@v1.2.3/logic-lib/logic.go",
                "package engine\nfunc Evaluate(){}\n",
            ),
            (
                "my cache/fork.test/dep@v1.8.0/api.go",
                "package dep\nfunc Run(){}\n",
            ),
        ] {
            let f = home.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, v).unwrap();
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "go_desktop_local_packages", "--nocapture"])
            .env("ALULA_GO_FIXTURE", "1")
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .env("GOENV", temp.path().join("go-env"))
            .env_remove("GOWORK")
            .env_remove("GOROOT")
            .env_remove("GOMODCACHE")
            .env_remove("GOPATH")
            .status()
            .unwrap();
        assert!(child.success());
        return;
    }
    let (tmp, mut index) = repo();
    let home = std::env::home_dir().unwrap();
    fs::write(tmp.path().join("go.mod"),"module orchard\ngo 1.25.1\nrequire (\nacme.test/Data v1.2.3 // indirect\nexample.org/dep v1.0.0\n)\nreplace example.org/dep v1.0.0 => fork.test/dep v1.7.0\n").unwrap();
    fs::write(tmp.path().join("service/order.go"),"package service\nimport (\n\"fmt\"\n\"acme.test/Data/impl\"\n\"example.org/dep\"\n\"acme.test/Data/logic-lib\"\n)\nfunc Work(){fmt.Println();impl.Calculate();dep.Run();engine.Evaluate()}\n").unwrap();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let text = id.read(8192).unwrap();
    index
        .refresh(
            tmp.path(),
            &SearchOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
    for (name, path) in [
        (
            "Evaluate",
            "my cache/acme.test/!data@v1.2.3/logic-lib/logic.go",
        ),
        ("Println", "sdk/go1.25.1/src/fmt/fmt.go"),
        ("Calculate", "my cache/acme.test/!data@v1.2.3/impl/data.go"),
        ("Run", "my cache/fork.test/dep@v1.7.0/api.go"),
    ] {
        for db in [None, Some(&index)] {
            let r = resolve(
                db,
                Query {
                    source: &id,
                    text: &text,
                    offset: text.find(name).unwrap() + 1,
                    intent: Intent::Declaration,
                    cancel: &AtomicBool::new(false),
                },
            )
            .unwrap();
            assert_eq!(r.targets.len(), 1, "{r:?}");
            let target = &r.targets[0].source;
            assert_eq!(
                target.root().join(target.path()),
                home.join(path).canonicalize().unwrap()
            );
            assert!(target.git_path().is_none());
            if db.is_some() {
                let refs = lookup(target, &index, name, Intent::References);
                assert!(
                    refs.targets.iter().any(|t| t.source == id),
                    "{name}: {refs:?}"
                );
            }
        }
    }
    // The workspace controls the toolchain even for a nested module and
    // subsequent requests originating from read-only dependency documents.
    fs::write(
        tmp.path().join("service/go.mod"),
        "module nested\ngo 1.19\n",
    )
    .unwrap();
    fs::write(
        tmp.path().join("go.work"),
        "go 1.25.1 // local\nuse ./service\n",
    )
    .unwrap();
    let sdk = home.join("sdk/go1.25.1").canonicalize().unwrap();
    let older = home.join("sdk/go1.19.13").canonicalize().unwrap();
    let detect = |src: &SourceId| {
        GoPaths::detect(Some(src), Default::default()).paths[0]
            .clone()
            .unwrap()
    };
    assert_eq!(detect(&id), sdk);
    let stdlib = lookup(&id, &index, "Println", Intent::Declaration)
        .targets
        .remove(0)
        .source;
    assert_eq!(detect(&stdlib), sdk);
    fs::write(tmp.path().join("go.work"), "go 1.25.0\nuse ./service\n").unwrap();
    assert_eq!(detect(&id), sdk);
    assert_eq!(
        GoPaths::detect(Some(&id), [Some(older.clone()), None, None]).paths[0].as_ref(),
        Some(&older)
    );
    fs::write(
        tmp.path().join("go.work"),
        "go 1.19\ntoolchain go1.25.1\nuse ./service\n",
    )
    .unwrap();
    assert_eq!(detect(&id), sdk);
    fs::write(tmp.path().join("go.work"), "go 1.19\nuse ./service\n").unwrap();
    assert_eq!(detect(&id), older);
}

#[test]
fn go_server_navigation_and_fallback() {
    let (tmp, index) = repo();
    let id = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let disabled = lsp::Client::new(
        std::collections::BTreeMap::from([("go".into(), "/nonexistent/alula/gopls".into())]),
        2,
    );
    let res = resolve_with_server(
        Some(&index),
        Query {
            source: &id,
            text: MAIN,
            offset: MAIN.find("NewPrice").unwrap() + 1,
            intent: Intent::Declaration,
            cancel: &AtomicBool::new(false),
        },
        &[],
        Default::default(),
        Some(&disabled),
    )
    .unwrap();
    assert_eq!(res.targets[0].source.path(), Path::new("price.go"));
    assert!(disabled.status().contains("内置"));
    assert!(disabled.status().contains("/nonexistent/alula/gopls"));
    let Ok(gopls) = std::env::var("ALULA_TEST_GOPLS") else {
        return;
    };
    let root = tmp.path();
    fs::write(root.join("go.mod"), "module orchard\ngo 1.22\n").unwrap();
    let local = "package service\nimport \"strings\"\nfunc text(){strings.Join(nil, \"\")}\n";
    fs::write(root.join("service/order.go"), local).unwrap();
    let sdk = GoPaths::detect(Some(&id), Default::default());
    let hit = lookup(&id, &index, "Join", Intent::Smart);
    assert_eq!(hit.targets.len(), 1);
    assert_eq!(
        hit.targets[0].source.root(),
        sdk.paths[0].as_ref().unwrap().join("src")
    );
    assert_eq!(
        hit.targets[0].source.path(),
        Path::new("strings/strings.go")
    );
    assert!(hit.targets[0].source.git_path().is_none());
    let client = lsp::Client::new([("go".to_owned(), gopls)].into(), 20);
    let from_server = resolve_with_server(
        None,
        Query {
            source: &id,
            text: local,
            offset: local.find("Join").unwrap(),
            intent: Intent::Declaration,
            cancel: &AtomicBool::new(false),
        },
        &[],
        Default::default(),
        Some(&client),
    )
    .unwrap();
    assert_eq!(from_server.targets[0].source, hit.targets[0].source);
    assert_eq!(
        from_server.targets[0].evidence,
        Evidence::LanguageServer,
        "{}",
        client.status()
    );
    let code = "package service\nfunc call(){ _ = \"测试🎵\"; PrintValue() }\n";
    fs::write(root.join("service/order.go"), code).unwrap();
    let defs = "package service\nfunc PrintValue(){}\ntype Parser interface{\n Decode()\n}\ntype Alternate interface { Decode() }\ntype Example struct{}\nfunc (Example) Decode(){}\n";
    fs::write(root.join("service/defs.go"), defs).unwrap();
    let def = SourceId::project(root, Path::new("service/defs.go")).unwrap();

    for (src, body, name, intent, expected) in [
        (&id, code, "PrintValue", Intent::Declaration, &def),
        (&def, defs, "PrintValue", Intent::References, &id),
        (&def, defs, "Parser", Intent::Implementations, &def),
    ] {
        let r = resolve_with_server(
            None,
            Query {
                source: src,
                text: body,
                offset: body.find(name).unwrap() + 1,
                intent,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            Some(&client),
        )
        .unwrap();
        assert!(
            r.targets
                .iter()
                .any(|t| &t.source == expected && t.evidence == Evidence::LanguageServer),
            "{r:?} {}",
            client.status()
        );
    }
    let interface = defs.find("Decode").unwrap();
    let body = defs.rfind("Decode").unwrap();
    for (offset, intent, role, destination) in [
        (
            interface,
            Intent::Implementations,
            Role::Implementation,
            body,
        ),
        (body, Intent::Interfaces, Role::Interface, interface),
    ] {
        let result = resolve_with_server(
            None,
            Query {
                source: &def,
                text: defs,
                offset,
                intent,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            Some(&client),
        )
        .unwrap();
        assert!(
            result
                .targets
                .iter()
                .any(|t| t.source == def && t.position.offset(defs) == Some(destination)),
            "{result:?}"
        );
        assert!(
            result
                .targets
                .iter()
                .all(|t| t.evidence == Evidence::LanguageServer && t.role == role),
            "{result:?}"
        );
    }
}

#[test]
fn sdk_paths_resolve_installed_sources_read_only() {
    let (repo, _) = repo();
    let install = tempfile::tempdir().unwrap();
    let root = install.path().canonicalize().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(root.join("bin")).unwrap();
        for name in ["php", "javac"] {
            let tool = root.join("bin").join(name);
            fs::write(&tool, b"").unwrap();
            fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    for (lang, file, code, definition, dir, body) in [
        #[cfg(unix)]
        (
            "java",
            "Demo.java",
            "import sdk.tools.Clock; class Demo { Clock time; }",
            "Clock",
            "src/sdk/tools/Clock.java",
            "package sdk.tools; public class Clock {}",
        ),
        #[cfg(unix)]
        (
            "php",
            "Demo.php",
            r"<?php use Sdk\Tools\Clock; new Clock();",
            "Clock",
            "share/php/Sdk/Tools/Clock.php",
            r"<?php namespace Sdk\Tools; class Clock {}",
        ),
        (
            "python",
            "demo.py",
            "from libtools import render\nrender(3)",
            "render",
            "lib/python3.11/site-packages/libtools.py",
            "def render(n): return n",
        ),
        (
            "c",
            "demo.c",
            "#include <tools.h>\nvoid f(){render(3);}",
            "render",
            "usr/include/tools.h",
            "void render(int n);",
        ),
    ] {
        let path = root.join(dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        fs::write(repo.path().join(file), code).unwrap();
        let id = SourceId::project(repo.path(), Path::new(file)).unwrap();
        let query = Query {
            source: &id,
            text: code,
            offset: code.rfind(definition).unwrap(),
            intent: Intent::Declaration,
            cancel: &AtomicBool::new(false),
        };
        let result = resolve_with_tools(
            None,
            query,
            &[],
            Default::default(),
            &[(lang.to_string(), root.clone())].into(),
            None,
        )
        .unwrap();
        assert_eq!(result.targets.len(), 1, "{lang}");
        let source = &result.targets[0].source;
        assert_eq!(source.root().join(source.path()), path);
        assert!(source.git_path().is_none());
        assert_eq!(source.read(4096).unwrap(), body);
    }
}

#[test]
fn go_struct_fields_follow_the_receiver_even_on_fallback() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let src = SourceId::project(root, Path::new("service/order.go")).unwrap();
    let caller = r#"package service
import model "orchard/domain"
func Save(row *model.Invoice, other model.Other, wrapped model.Wrap, ambiguous model.Both) {
    row.CreatedAt = 1
    row.UpdatedAt = 2
    other.CreatedAt = 3
    wrapped.CreatedAt = 4
    ambiguous.CreatedAt = 5
    row.Meta.Count = 6
}
"#;
    let types = r#"package domain
type (
    Invoice struct {
        CreatedAt, UpdatedAt int64 `json:"stamp"`
        Meta Stats
    }
    Stats struct { Count int }
    Other struct { CreatedAt int64 }
    Wrap struct { *Invoice }
    Both struct { Invoice; Other }
)
"#;
    fs::write(root.join(src.path()), caller).unwrap();
    fs::write(root.join("domain/types.go"), types).unwrap();
    let cancel = AtomicBool::new(false);
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    let disabled = lsp::Client::new([("go".into(), "/missing/gopls".into())].into(), 2);
    for (token, decl) in [
        ("row.CreatedAt", "CreatedAt,"),
        ("row.UpdatedAt", "UpdatedAt int64"),
        ("other.CreatedAt", "CreatedAt int64"),
        ("wrapped.CreatedAt", "CreatedAt,"),
        ("row.Meta.Count", "Count int"),
        ("ambiguous.CreatedAt", ""),
    ] {
        for server in [None, Some(&disabled)] {
            let result = resolve_with_server(
                Some(&index),
                Query {
                    source: &src,
                    text: caller,
                    offset: caller.find(token).unwrap() + token.rfind('.').unwrap() + 2,
                    intent: Intent::Smart,
                    cancel: &cancel,
                },
                &[],
                Default::default(),
                server,
            )
            .unwrap();
            assert_eq!(
                result.targets.len(),
                usize::from(!decl.is_empty()),
                "{token} {result:?}"
            );
            if let Some(t) = result.targets.first() {
                assert_eq!(t.source.git_path(), Some(Path::new("domain/types.go")));
                assert_eq!(t.position.offset(types), types.find(decl), "{token}");
                assert!(t.verify(types));
            }
        }
    }
    let owner = SourceId::project(root, Path::new("domain/types.go")).unwrap();
    let refs = lookup(&owner, &index, "CreatedAt", Intent::Smart);
    assert_eq!(
        refs.targets
            .iter()
            .map(|t| t.position.row)
            .collect::<Vec<_>>(),
        vec![3, 6],
        "{refs:?}"
    );
    assert_eq!(
        lookup(&owner, &index, "UpdatedAt", Intent::Smart).intent,
        Intent::References
    );
}

#[cfg(unix)]
#[test]
fn go_server_survives_request_error_and_one_timeout() {
    let (tmp, _) = repo();
    let src = SourceId::project(tmp.path(), Path::new("service/order.go")).unwrap();
    let bin = tempfile::tempdir().unwrap();
    let script = bin.path().join("server.py");
    fs::write(&script,r#"import json,sys
count=0
def reply(i,**fields):
    blob=json.dumps(dict(id=i,jsonrpc='2.0',**fields)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(blob)+blob)
    sys.stdout.buffer.flush()
while True:
    line=sys.stdin.buffer.readline()
    if not line: break
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    msg=json.loads(sys.stdin.buffer.read(size))
    if msg['method']=='$/cancelRequest':
        reply(msg['params']['id'],result=[])
        continue
    if 'id' not in msg: continue
    i=msg['id']
    if msg['method']=='initialize':
        reply(i,result={'capabilities':{}})
        continue
    count+=1
    if count==1:
        reply(i,error={'code':-32001,'message':'no package metadata for file'})
    elif count in (2,4):
        reply(i,result=[dict(uri=msg['params']['textDocument']['uri'],range={'start':{'line':5,'character':5}})])
    else:
        continue
"#).unwrap();
    let server = lsp::Client::new(
        [("go".into(), format!("python3 '{}'", script.display()))].into(),
        2,
    );
    let run = || {
        resolve_with_server(
            None,
            Query {
                source: &src,
                text: MAIN,
                offset: MAIN.find("NewPrice").unwrap(),
                intent: Intent::Declaration,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            Some(&server),
        )
        .unwrap()
        .targets[0]
            .evidence
    };
    assert_ne!(run(), Evidence::LanguageServer);
    assert!(
        server.status().contains("no package metadata"),
        "{}",
        server.status()
    );
    let pid = server.process_id().unwrap();
    assert_eq!(run(), Evidence::LanguageServer);
    assert_ne!(run(), Evidence::LanguageServer);
    assert!(server.status().contains("超时"));
    assert_eq!(run(), Evidence::LanguageServer);
    assert_eq!(server.process_id(), Some(pid));
    assert_ne!(run(), Evidence::LanguageServer);
    assert_ne!(run(), Evidence::LanguageServer);
    assert_eq!(server.process_id(), None);
}

#[test]
fn go_delegated_method_prefers_verified_factory_before_common_names() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let caller = r#"package service
import "orchard/contracts/items"
type (
    Facade struct { store items.Storage }
)
func (f *Facade) Lookup(id int) string {
    return f.store.Lookup(id)
}
func (f *Facade) Close() error {return nil}
"#;
    for (path, text) in [
        ("service/f.go", caller),
        (
            "contracts/items/api.go",
            r#"package items
import db "orchard/z/items"
type Storage interface { Lookup(id int) string; Close() error }
func NewStore() Storage { return db.Create() }
"#,
        ),
        (
            "z/items/repo.go",
            "package items\ntype StorageImpl struct{}\nfunc Create() *StorageImpl {return &StorageImpl{}}\nfunc (r *StorageImpl) Lookup(key int) string {return \"\"}\n",
        ),
        (
            "z/items/close.go",
            "package items\nfunc (r *StorageImpl) Close() error {return nil}\n",
        ),
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), text).unwrap();
    }
    // Unrelated packages would consume the search budget before z/items.
    for i in 0..200 {
        let dir = root.join(format!("noise{i}"));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("db.go"),
            "package noise\ntype DB struct{}\nfunc(d DB) Lookup(){}\n",
        )
        .unwrap();
    }
    let id = SourceId::project(root, Path::new("service/f.go")).unwrap();
    let cancel = AtomicBool::new(false);
    let query = |intent| Query {
        source: &id,
        text: caller,
        offset: caller.find(".Lookup").unwrap() + 2,
        intent,
        cancel: &cancel,
    };
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    for db in [None, Some(&index)] {
        for intent in [Intent::Smart, Intent::Implementations] {
            let r = resolve(db, query(intent)).unwrap();
            assert_eq!(r.targets.len(), 1, "{r:?}");
            assert_eq!(r.targets[0].source.path(), Path::new("z/items/repo.go"));
            assert_eq!(r.targets[0].position.row, 3);
            assert!(!r.truncated);
        }
        let r = resolve(db, query(Intent::Declaration)).unwrap();
        assert_eq!(
            r.targets[0].source.path(),
            Path::new("contracts/items/api.go")
        );
    }
    let factory = root.join("contracts/items/api.go");
    let original = fs::read_to_string(&factory).unwrap();
    fs::write(
        &factory,
        format!("{original}func Alternative() Storage {{ return db.Create() }}\n"),
    )
    .unwrap();
    assert_eq!(
        resolve(Some(&index), query(Intent::Smart)).unwrap().targets[0].role,
        Role::Interface
    );
    fs::write(&factory, original).unwrap();
    fs::write(
        root.join("z/items/close.go"),
        "package items\nfunc (r *StorageImpl) Close() int {return 0}\n",
    )
    .unwrap();
    let fallback = resolve(Some(&index), query(Intent::Smart)).unwrap();
    assert_eq!(fallback.targets[0].role, Role::Interface);
}

#[cfg(unix)]
#[test]
fn cold_servers_receive_runtime_limits_and_retry_while_indexing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("project");
    fs::create_dir_all(project.join("sub")).unwrap();
    fs::write(
        project.join("sub/go.mod"),
        "module example.test/sub\ngo 1.20\n",
    )
    .unwrap();
    let node = root.join("node runtime");
    fs::create_dir_all(node.join("bin")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", node.join("bin/node")).unwrap();
    let script = root.join("server.py");
    fs::write(&script, r#"import sys,json,os,shutil,time
def send(**fields):
    data=json.dumps(dict(jsonrpc='2.0',**fields)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
calls=0
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    m=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in m: continue
    if m.get('id')=='config':
        assert m['result']==[None]
        send(method='indexingEnded',params=[None])
        continue
    if m['method']=='initialize':
        rust_status=m['params']['capabilities'].get('experimental',{}).get('serverStatusNotification')
        print(os.getenv('GOMEMLIMIT'),os.getenv('NODE_OPTIONS'),shutil.which('node'),m['params']['rootUri'],file=open('env.txt','w'))
        send(id=m['id'],result={'capabilities':{}})
        continue
    calls+=1
    if calls==5 and m['params']['textDocument']['uri'].endswith('.go'):
        send(id=m['id'],error={'code':-32801,'message':'snapshot changed'})
        continue
    if calls==4 and m['params']['textDocument']['uri'].endswith('.go'):
        send(id=m['id'],result=[dict(uri=m['params']['textDocument']['uri'].replace('main.go','generated.go'),range={'start':{'line':2,'character':5}})])
        continue
    php=m['params']['textDocument']['uri'].endswith('.php')
    if m['params']['textDocument']['uri'].endswith('.rs') and calls==1:
        assert rust_status
        send(method='experimental/serverStatus',params={'quiescent':False})
        send(id=m['id'],result=[])
        time.sleep(0.15)
        send(method='experimental/serverStatus',params={'quiescent':True})
    elif php and calls in (1,3):
        send(method='indexingStarted',params=[None])
        send(id=m['id'],result=[])
        send(id='config',method='workspace/configuration',params={'items':[{'section':'intelephense'}]})
    elif not php and calls==1:
        send(id=m['id'],result=None)
    else:
        send(id=m['id'],result=[dict(uri=m['params']['textDocument']['uri'],range={'start':{'line':1,'character':0}})])
"#).unwrap();
    for (lang, ext, body) in [
        (
            "go",
            "go",
            "package sub\nfunc hit() {}\nfunc run(){ hit() }",
        ),
        ("php", "php", "<?php\nfunction hit() {}\nhit();"),
        ("rust", "rs", "// rust\nfn hit() {}\nfn main(){ hit() }"),
    ] {
        let path = format!("sub/main.{ext}");
        fs::write(project.join(&path), body).unwrap();
        let source = SourceId::project(&project, Path::new(&path)).unwrap();
        let client = lsp::Client::new(
            [(lang.into(), format!("python3 '{}'", script.display()))].into(),
            2,
        );
        let query = || {
            resolve_with_tools(
                None,
                Query {
                    source: &source,
                    text: body,
                    offset: body.rfind("hit").unwrap(),
                    intent: Intent::Declaration,
                    cancel: &AtomicBool::new(false),
                },
                &[],
                Default::default(),
                &[("node".into(), node.clone())].into(),
                Some(&client),
            )
            .unwrap()
        };
        let first = query();
        let pid = client.process_id();
        let second = query();
        assert!(pid.is_some() && pid == client.process_id());
        let env = fs::read_to_string(project.join("env.txt")).unwrap();
        if lang == "go" {
            let generated = format!(
                "package sub\n// {}\nfunc hit() {{}}",
                "x".repeat(2 * 1024 * 1024)
            );
            fs::write(project.join("sub/generated.go"), &generated).unwrap();
            let large = query();
            assert_eq!(large.targets.len(), 1, "{}", client.status());
            let target = &large.targets[0];
            assert_eq!(target.evidence, Evidence::LanguageServer);
            assert_eq!(target.source.path(), Path::new("sub/generated.go"));
            assert!(target.verify(&generated));
            assert_eq!(target.position.offset(&generated), generated.find("hit"));
            let refreshed = query();
            assert_eq!(refreshed.targets[0].evidence, Evidence::LanguageServer);
            assert_eq!(pid, client.process_id());
            assert!(env.contains("MiB") && env.trim().ends_with("/sub"), "{env}");
        } else if lang == "php" {
            assert!(
                env.contains("--max-old-space-size=") && env.contains("node runtime/bin/node"),
                "{env}"
            );
        }
        for query in [first, second] {
            assert!(
                query
                    .targets
                    .iter()
                    .any(|t| t.evidence == Evidence::LanguageServer && t.position.row == 1),
                "{}",
                client.status()
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn missing_runtime_blocks_only_the_affected_server_and_recovers() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let sdk = root.join("Node runtime");
    fs::create_dir_all(sdk.join("bin")).unwrap();
    let project = root.join("repository");
    fs::create_dir(&project).unwrap();
    let server = root.join("intelephense");
    fs::write(&server, "#!/usr/bin/env node\n").unwrap();
    fs::set_permissions(&server, fs::Permissions::from_mode(0o755)).unwrap();
    let body = "<?php\nfunction hit() {}\nhit();";
    let id = SourceId::project(&project, Path::new("entry.php")).unwrap();
    fs::write(project.join(id.path()), body).unwrap();
    let client = lsp::Client::new(
        [("php".into(), format!("'{}' --stdio", server.display()))].into(),
        2,
    );
    let query = || {
        resolve_with_tools(
            None,
            Query {
                source: &id,
                text: body,
                offset: body.rfind("hit").unwrap(),
                intent: Intent::Declaration,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            &[("node".into(), sdk.clone())].into(),
            Some(&client),
        )
        .unwrap()
    };
    let first = query();
    assert!(
        client.status().contains("Node.js")
            && client.status().contains("安装")
            && client.status().contains("内置导航"),
        "{}",
        client.status()
    );
    assert_eq!(first.targets[0].position.row, 1);
    assert_eq!(client.process_id(), None);
    let node = sdk.join("bin/node");
    fs::write(&node, "#!/bin/sh\ntouch invoked\n").unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    query();
    assert!(project.join("invoked").exists());
    fs::remove_file(&node).unwrap();
    std::os::unix::fs::symlink(project.join("invoked"), &node).unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    query();
    assert!(client.status().contains("Node.js"), "{}", client.status());
}

#[cfg(unix)]
#[test]
fn composer_inherited_method_is_a_read_only_lsp_target() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("repo");
    let dep = project.join("vendor/demo/lib");
    fs::create_dir_all(dep.join("src")).unwrap();
    let tool = root.join("server.py");
    fs::write(&tool,r#"import json,sys,pathlib
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    m=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in m: continue
    result={'capabilities':{}} if m['method']=='initialize' else [
        dict(uri=pathlib.Path(f'vendor/demo/{pkg}/src/ParentClass.php').absolute().as_uri(),range={'start':{'line':2,'character':4},'end':{'line':4,'character':6}}) for pkg in ['lib','outside','unknown']]
    data=json.dumps(dict(id=m['id'],jsonrpc='2.0',result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#).unwrap();
    let body =
        "<?php\nclass Child extends ParentClass { function listAll(){ $this->sortRows(); } }";
    let id = SourceId::project(&project, Path::new("Child.php")).unwrap();
    fs::write(project.join(id.path()), body).unwrap();
    let parent =
        "<?php\nclass ParentClass {\n    /** Sort */\n    public function sortRows() {\n    }\n}";
    for dir in [
        &dep,
        &root.join("outside"),
        &project.join("vendor/demo/unknown"),
    ] {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/ParentClass.php"), parent).unwrap();
    }
    fs::write(dep.join("composer.json"), r#"{"name":"demo/lib"}"#).unwrap();
    fs::write(
        root.join("outside/composer.json"),
        r#"{"name":"demo/outside"}"#,
    )
    .unwrap();
    symlink(root.join("outside"), project.join("vendor/demo/outside")).unwrap();
    let client = lsp::Client::new(
        [("php".into(), format!("python3 '{}'", tool.display()))].into(),
        3,
    );
    let r = resolve_with_server(
        None,
        Query {
            source: &id,
            text: body,
            offset: body.find("sortRows").unwrap(),
            intent: Intent::Smart,
            cancel: &AtomicBool::new(false),
        },
        &[],
        Default::default(),
        Some(&client),
    )
    .unwrap();
    assert_eq!(r.targets.len(), 1, "{}", client.status());
    let t = &r.targets[0];
    assert_eq!(t.evidence, Evidence::LanguageServer);
    assert_eq!(t.source.git_path(), None);
    assert_eq!(t.source.root(), dep);
    assert_eq!(t.source.path(), Path::new("src/ParentClass.php"));
    assert!(t.verify(parent));
    assert_eq!(
        t.position,
        Position::at(parent, parent.find("sortRows").unwrap()).unwrap()
    );
}

#[test]
fn missing_go_module_names_selected_version_and_rechecks_cache() {
    let (repo, _) = repo();
    let root = repo.path();
    let cache = tempfile::tempdir().unwrap();
    fs::write(root.join("go.mod"), "module orchard\nrequire other.org/money v1.1.0\nreplace other.org/money => fork.test/lib v1.2.3\n").unwrap();
    let id = SourceId::project(root, Path::new("service/order.go")).unwrap();
    let query = || {
        resolve_with_server(
            None,
            Query {
                source: &id,
                text: MAIN,
                offset: MAIN.find("NewPrice").unwrap(),
                intent: Intent::Smart,
                cancel: &AtomicBool::new(false),
            },
            &[],
            [None, None, Some(cache.path().to_owned())],
            None,
        )
    };
    for version in ["v1.2.2", "v1.2.3"] {
        let dir = cache.path().join(format!("fork.test/lib@{version}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("money.go"),
            "package money\nfunc NewPrice(int){}\n",
        )
        .unwrap();
        if version == "v1.2.2" {
            let error = query().unwrap_err().to_string();
            assert!(
                error.contains("fork.test/lib@v1.2.3") && error.contains("下载"),
                "{error}"
            );
        } else {
            let target = &query().unwrap().targets[0];
            assert_eq!(target.source.root(), dir.canonicalize().unwrap());
            assert!(target.source.git_path().is_none());
        }
    }
}

#[cfg(unix)]
#[test]
fn lsp_file_limit_handles_generated_targets_and_the_next_hop() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let script = root.join("server.py");
    fs::write(
        &script,
        r#"import sys,json
while line:=sys.stdin.buffer.readline():
    size=int(line.split(b':')[1])
    sys.stdin.buffer.readline()
    m=json.loads(sys.stdin.buffer.read(size))
    if 'id' not in m: continue
    if m['method']=='initialize':
        result={'capabilities':{}}
    else:
        uri=m['params']['textDocument']['uri']
        other='generated.go' if uri.endswith('/main.go') else 'main.go'
        result=[dict(uri=uri.rsplit('/',1)[0]+'/'+other,range={'start':{'line':1,'character':5}})]
    data=json.dumps(dict(jsonrpc='2.0',id=m['id'],result=result)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n'%len(data)+data)
    sys.stdout.buffer.flush()
"#,
    )
    .unwrap();
    fs::write(root.join("go.mod"), "module sample\ngo 1.20\n").unwrap();
    let small = "package sample\nfunc Run(){ Large() }\n";
    let large = format!(
        "package sample\nfunc Large(){{ Run() }}\n//{}",
        "x".repeat(8 * 1024 * 1024)
    );
    fs::write(root.join("main.go"), small).unwrap();
    fs::write(root.join("generated.go"), &large).unwrap();
    let client = |limit| {
        lsp::Client::new(
            [("go".into(), format!("python3 '{}'", script.display()))].into(),
            5,
        )
        .with_file_limit(limit)
    };
    let jump = |client: &lsp::Client, path: &str, text: &str, name: &str| {
        let source = SourceId::project(&root, Path::new(path)).unwrap();
        resolve_with_server(
            None,
            Query {
                source: &source,
                text,
                offset: text.find(name).unwrap(),
                intent: Intent::Smart,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            Some(client),
        )
    };
    let limited = client(8);
    let miss = jump(&limited, "main.go", small, "Large").unwrap();
    assert!(
        miss.targets.is_empty() && limited.status().contains("8 MiB"),
        "{}",
        limited.status()
    );
    let raised = client(12);
    for (path, text, name, target) in [
        ("main.go", small, "Large", large.as_str()),
        ("generated.go", &large, "Run", small),
    ] {
        let r = jump(&raised, path, text, name).unwrap();
        assert_eq!(r.targets.len(), 1);
        assert_eq!(r.targets[0].evidence, Evidence::LanguageServer);
        assert!(r.targets[0].verify(target));
        assert_eq!(r.targets[0].position.offset(target), target.find(name));
    }
}

#[test]
fn go_snapshot_struct_keys_bindings_and_method_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let source = SourceId::project(tmp.path(), Path::new("view.go")).unwrap();
    let text = r#"package view
type Other struct { Label string }
type Action interface { Run() string }
type Button struct { Label string }
func (b Button) Run() string { return b.Label }
func Show(input Button) string {
    active := Button{Label: input.Label}
    if ok() { active := Other{}; println(active.Label) }
    return active.Run()
}
func invoke(a Action) string { return a.Run() }
"#;
    fs::write(
        tmp.path().join("view.go"),
        "<<<<<<< HEAD\n=======\n>>>>>>> side\n",
    )
    .unwrap();
    let mut failures = vec![];
    for (needle, skip, intent, expected) in [
        ("Button{", 0, Intent::Smart, 3),
        ("Button{", 0, Intent::Implementations, 3),
        ("Label:", 0, Intent::Smart, 3),
        ("input.Label", 6, Intent::Smart, 3),
        ("input.Label", 0, Intent::Smart, 5),
        ("b.Label", 0, Intent::Smart, 4),
        ("active.Run", 0, Intent::Smart, 6),
        ("active.Run", 7, Intent::Smart, 4),
        ("active.Label", 0, Intent::Smart, 7),
        ("a.Run", 2, Intent::Implementations, 4),
        ("a.Run", 2, Intent::Smart, 2),
        ("Action interface", 0, Intent::Implementations, 3),
        ("Button struct", 0, Intent::Interfaces, 2),
        ("(b Button) Run", 11, Intent::Interfaces, 2),
        ("active :=", 0, Intent::Smart, 8),
    ] {
        let result = resolve(
            None,
            Query {
                source: &source,
                text,
                offset: text.find(needle).unwrap() + skip,
                intent,
                cancel: &AtomicBool::new(false),
            },
        );
        if !result.as_ref().is_ok_and(|r| {
            r.targets.len() == 1
                && r.targets[0].position.row == expected
                && r.targets[0].verify(text)
        }) {
            failures.push(format!(
                "{needle} + {skip} {intent:?} expected {expected}, got {:?}",
                result.map(|r| r.targets.iter().map(|t| t.position).collect::<Vec<_>>())
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn go_package_values_dispatch_references_and_respect_scope() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let source = SourceId::project(root, Path::new("logic/values.go")).unwrap();
    let text = "package service\nvar (\n prefix = \"part\"\n first, second = 1, 2\n)\nconst (\n Start, End = 3, 4\n)\nfunc name() string { return prefix }\nfunc shadow(prefix string) string { return prefix }\nfunc f() { prefix := prefix; _ = prefix; _ = End }\n";
    let other = "package service\nfunc count() int { return second + End }\nfunc local() { var second = 2; _ = second }\ntype Record struct { prefix int }\nfunc field(r Record) int { return r.prefix }\n";
    let caller = "package client\nimport s \"orchard/logic\"\nvar value = s.End\nfunc noise() { _ = End; _ = prefix; _ = second }\n";
    let implicit = "package client\nimport \"orchard/logic\"\nvar last = service.End\nfunc shadow(service struct{ End int }) { _ = service.End }\n";
    let files = [
        "logic/values.go",
        "logic/other.go",
        "client/read.go",
        "client/plain.go",
    ]
    .map(std::path::PathBuf::from);
    for (path, content) in files.iter().zip([text, other, caller, implicit]) {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), content).unwrap();
    }
    let cancel = AtomicBool::new(false);
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    for db in [None, Some(&index)] {
        let query = |id: &SourceId, body: &str, at| {
            resolve_with_files(
                db,
                Query {
                    source: id,
                    text: body,
                    offset: at,
                    intent: Intent::Smart,
                    cancel: &cancel,
                },
                if db.is_none() { &files } else { &[] },
            )
            .unwrap()
        };
        for (name, mut wanted) in [
            ("prefix", vec![(0, 9), (0, 11)]),
            ("second", vec![(1, 2)]),
            ("End", vec![(0, 11), (1, 2), (2, 3), (3, 3)]),
        ] {
            let start = text.find(name).unwrap();
            let hits = query(&source, text, start);
            assert_eq!(hits.intent, Intent::References, "{hits:?}");
            let mut locations = Vec::new();
            for t in &hits.targets {
                let i = files.iter().position(|p| p == t.source.path()).unwrap();
                let body = t.source.read(4096).unwrap();
                assert!(t.verify(&body));
                locations.push((i, t.position.row + 1));
                let pos = t.position.offset(&body).unwrap();
                let back = query(&t.source, &body, pos + 1);
                assert_eq!(back.targets.len(), 1, "{back:?}");
                assert_eq!(back.targets[0].source, source);
                assert_eq!(back.targets[0].position.offset(text), Some(start));
            }
            locations.sort();
            wanted.sort();
            assert_eq!(locations, wanted, "{name}: {hits:?}");
        }
    }
}

#[test]
fn go_package_values_upgrade_old_index_once() {
    let (tmp, mut index) = repo();
    let root = tmp.path();
    let cancel = AtomicBool::new(false);
    fs::write(
        root.join("var.go"),
        "package values\nvar (\n label = \"test\"\n)\nfunc read() string { return label }\n",
    )
    .unwrap();
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    drop(index);
    let path = root.join(".git/cache.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA user_version=6; UPDATE symbol SET kind=1 WHERE name='label';")
        .unwrap();
    drop(db);
    assert!(open_index(&path, root).is_err());
    let mut writer = SymbolIndex::open(&path).unwrap();
    let opts = SearchOptions::default();
    let changed = writer.refresh(root, &opts, &cancel).unwrap();
    let count = list_files(root, 1000)
        .unwrap()
        .iter()
        .filter(|p| {
            let lang = LanguageId::detect(p);
            matches!(lang, LanguageId::Go | LanguageId::Python)
                || lang.compatible(LanguageId::JavaScript)
        })
        .count();
    assert_eq!(changed.indexed, count);
    assert_eq!(
        writer.refresh(root, &opts, &cancel).unwrap(),
        IndexUpdate::default()
    );
    let reader = open_index(&path, root).unwrap();
    for kind in [SymbolKind::Definition, SymbolKind::Reference] {
        assert_eq!(reader.find("label", Some(kind), 10).unwrap().len(), 1);
    }
}

#[test]
fn markdown_outline_keeps_hierarchy_and_source_coordinates() {
    let tmp = tempfile::tempdir().unwrap();
    let id = SourceId::project(tmp.path(), Path::new("notes.MARKDOWN")).unwrap();
    let text = "\u{feff}---\r\n# 配置\r\n---\r\n# 开始 **阅读** ###\r\n正文\r\n\r\n\
        ~~~markdown\r\n# 示例\r\n~~~\r\n\r\n\
        ### 第三层 `a`\r\n#### [跳转](https://example.org)\r\n\
        第 **二** 层\r\n---\r\n###### 跨级\r\n## 同级\r\n# 结尾\r\n";
    let items = outline_items(&id, text.to_owned(), &AtomicBool::new(false)).unwrap();
    let expected = [
        ("开始 阅读", "开始", None),
        ("第三层 a", "第三层", Some(0)),
        ("跳转", "[跳转]", Some(1)),
        ("第 二 层", "第 **二", Some(0)),
        ("跨级", "跨级", Some(3)),
        ("同级", "同级", Some(0)),
        ("结尾", "结尾", None),
    ];
    assert_eq!(items.len(), expected.len(), "{items:#?}");
    for (item, level) in items.iter().zip([1, 3, 4, 2, 6, 2, 1]) {
        assert_eq!(item.kind, OutlineKind::Heading(level));
    }
    for (item, (label, start, parent)) in items.iter().zip(expected) {
        assert_eq!(item.label, label);
        assert_eq!(item.parent, parent);
        assert_eq!(item.target.position.offset(text), text.find(start));
        assert_eq!(item.target.source, id);
        assert!(item.target.verify(text));
    }
    assert!(outline_items(&id, text.to_owned(), &AtomicBool::new(true)).is_err());
}

#[test]
fn markdown_outline_matches_displayed_labels_and_keeps_the_bom_offset() {
    let tmp = tempfile::tempdir().unwrap();
    let id = SourceId::project(tmp.path(), Path::new("文档.md")).unwrap();
    let text = "\u{feff}# 首页 <b>标题</b>\n\n> ## ![标志](logo.png)\n\n## 标志\n\n```\n# 非标题\n";
    let items = outline_items(&id, text.to_owned(), &AtomicBool::new(false)).unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].label, "首页 标题");
    assert_eq!(items[0].target.position.offset(text), text.find("首页"));
    assert_eq!(items[1].label, "标志");
    assert_eq!(items[1].target.position.offset(text), text.find("!["));
    assert_eq!(items[1].parent, Some(0));
    assert_eq!(items[2].label, items[1].label);
    assert_eq!(items[2].target.position.offset(text), text.rfind("标志"));
    assert_eq!(items[2].parent, Some(0));
}

#[test]
fn typed_outline_preserves_index_positions_and_omits_expressions() {
    use OutlineKind::*;
    let tmp = tempfile::tempdir().unwrap();
    let source = SourceId::project(tmp.path(), Path::new("model.go")).unwrap();
    let text = "package demo\nvar Err = errors.New(\"hidden\")\ntype 订单 struct { ID int; Name string }\ntype Store interface { Save(ctx Context, order 订单) error }\nfunc (d *DB) Save(ctx Context, order 订单) error { return Err }\nfunc visit(a,b int) {}\n";
    let cancel = AtomicBool::new(false);
    let items = outline_items(&source, text.into(), &cancel).unwrap();
    let expected = [
        (Variable, "Err", None),
        (Struct, "订单", None),
        (Field, "ID", Some(1)),
        (Field, "Name", Some(1)),
        (Interface, "Store", None),
        (Method, "Save(ctx, order)", Some(4)),
        (Method, "Save(ctx, order)", None),
        (Function, "visit(a, b)", None),
    ];
    assert_eq!(
        items
            .iter()
            .map(|e| (e.kind, e.label.as_str(), e.parent))
            .collect::<Vec<_>>(),
        expected
    );
    let definitions = document_symbols(source.path(), text, &cancel).unwrap();
    let definitions = definitions
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .collect::<Vec<_>>();
    assert_eq!(definitions.len(), items.len());
    for (item, def) in items.iter().zip(definitions) {
        assert!(item.target.verify(text));
        assert_eq!(
            item.target.position,
            Position {
                row: def.line - 1,
                byte: def.column - 1
            }
        );
        assert_eq!(item.target.source, source);
    }
}

#[test]
fn workbench_heading_preserves_code_and_nested_symbol_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let items = |path: &str, text: &str| {
        let source = SourceId::project(tmp.path(), Path::new(path)).unwrap();
        outline_items(&source, text.into(), &AtomicBool::new(false)).unwrap()
    };
    let md = items("doc.md", "# **:sparkles:** `:rocket:` :unknown_code:");
    assert_eq!(md[0].label, "✨ :rocket: :unknown_code:");
    assert_eq!(md[0].target.position.byte, 2);
    let py = items(
        "nested.py",
        "class Outer:\n    def run(self):\n        pass\n\n    def next(self):\n        pass\n",
    );
    assert_eq!(py.iter().map(|s| s.end_row).collect::<Vec<_>>(), [5, 2, 5]);
    assert_eq!(py[1].parent, Some(0));
}
