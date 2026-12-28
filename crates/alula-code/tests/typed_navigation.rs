use alula_code::{navigation::*, *};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

struct Project {
    dir: tempfile::TempDir,
    files: Vec<PathBuf>,
    index: SymbolIndex,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(
            std::process::Command::new("git")
                .current_dir(root)
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        for &(path, text) in files {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        }
        let mut index = SymbolIndex::open(&root.join(".git/nav.db")).unwrap();
        index
            .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
            .unwrap();
        let files = list_files(root, 100).unwrap();
        Self { dir, files, index }
    }

    fn check(&self, caller: &str, needle: &str, intent: Intent, expected: &[(&str, &str)]) {
        let root = self.dir.path();
        let text = fs::read_to_string(root.join(caller)).unwrap();
        let source = SourceId::project(root, Path::new(caller)).unwrap();
        let offset = text.rfind(needle).unwrap();
        for db in [None, Some(&self.index)] {
            let hits = resolve_with_files(
                db,
                Query {
                    source: &source,
                    text: &text,
                    offset,
                    intent,
                    cancel: &AtomicBool::new(false),
                },
                &self.files,
            )
            .unwrap();
            assert_eq!(
                hits.targets.len(),
                expected.len(),
                "{caller} {needle}, indexed={} {hits:?}",
                db.is_some()
            );
            for (t, &(file, token)) in hits.targets.iter().zip(expected) {
                let body = fs::read_to_string(root.join(file)).unwrap();
                assert_eq!(t.source.path(), Path::new(file), "{hits:?}");
                assert!(t.verify(&body));
                assert_eq!(t.position.offset(&body), body.find(token), "{hits:?}");
                assert!(matches!(t.evidence, Evidence::Package | Evidence::Document));
            }
        }
    }
}

#[test]
fn java_annotation_prefix_targets_the_type_and_preserves_references() {
    let declaration = "package audit; public @interface Trace { String value() default \"\"; }";
    let caller = "package app; import audit.Trace;\n// 测试 😀\n@Trace(\"x\") class App { @audit.Trace int n; }";
    let p = Project::new(&[("Trace.java", declaration), ("App.java", caller)]);
    let expected = &[("Trace.java", "Trace {")];
    for marker in [
        "@Trace",
        "Trace(",
        "@audit.Trace",
        "audit.Trace",
        ".Trace",
        "Trace int",
    ] {
        p.check("App.java", marker, Intent::Smart, expected);
    }
    let source = SourceId::project(p.dir.path(), Path::new("App.java")).unwrap();
    let query = |text: &str, offset, intent| {
        resolve_with_files(
            Some(&p.index),
            Query {
                source: &source,
                text,
                offset,
                intent,
                cancel: &AtomicBool::new(false),
            },
            &p.files,
        )
    };
    let refs = query(caller, caller.find("@Trace").unwrap(), Intent::References).unwrap();
    assert_eq!(refs.name, "Trace");
    assert_eq!(refs.intent, Intent::References);
    assert!(refs.targets.iter().any(|hit| {
        hit.source == source && hit.position.offset(caller) == caller.rfind("Trace int")
    }));
    for text in [
        "class App { String label = \"@Trace\"; }",
        "/* @Trace */ class App {}",
        "@interface Trace {}",
        "class App {} // @",
    ] {
        assert!(
            query(text, text.find('@').unwrap(), Intent::Smart).is_err(),
            "{text}"
        );
    }
}

#[test]
fn java_parameterized_ancestors_preserve_packages_arity_and_concrete_targets() {
    let p = Project::new(&[
        (
            "api/Processor.java",
            "package api; public interface Processor<T> { T process(T item); }",
        ),
        (
            "impl/Abstract.java",
            "package impl; import api.Processor; public abstract class Abstract<U> implements Processor<U> {}",
        ),
        (
            "impl/Longer.java",
            "package impl; abstract class Longer<X> extends Abstract<X> {}",
        ),
        (
            "impl/Text.java",
            "package impl; class Text extends Longer<String> { public int process(){return 0;} public String process(String x){ return x; } }",
        ),
        (
            "impl/Number.java",
            "package impl; class Number extends Abstract<Integer> { public Integer process(Integer x){ return x; } }",
        ),
        (
            "foreign/Fake.java",
            "package foreign; class Abstract<T> {} class Fake extends Abstract<String> { public String process(String x){return x;} }",
        ),
        (
            "impl/Loop.java",
            "package impl; class Loop extends Other {} class Other extends Loop { String process(String x){return x;} }",
        ),
        (
            "App.java",
            "package app; import api.Processor; class App { String call(Processor<String> proc){ return proc.process(\"α\"); } }",
        ),
    ]);
    p.check(
        "App.java",
        "process(",
        Intent::Implementations,
        &[("impl/Text.java", "process(String")],
    );
    p.check(
        "App.java",
        "Processor<String>",
        Intent::Implementations,
        &[("impl/Text.java", "Text extends")],
    );
    p.check(
        "App.java",
        "process(",
        Intent::Declaration,
        &[("api/Processor.java", "process(T")],
    );
    p.check(
        "api/Processor.java",
        "process(T",
        Intent::Implementations,
        &[
            ("impl/Number.java", "process(Integer"),
            ("impl/Text.java", "process(String"),
        ],
    );
    p.check(
        "api/Processor.java",
        "Processor<",
        Intent::Implementations,
        &[
            ("impl/Number.java", "Number extends"),
            ("impl/Text.java", "Text extends"),
        ],
    );
}

#[test]
fn ecma_named_star_and_default_reexports_follow_the_exported_binding() {
    let p = Project::new(&[
        (
            "src/ui.tsx",
            "import { VIEW as version, TOKEN, internal, missing } from './api.js';\nconsole.log(version, TOKEN, internal, missing);",
        ),
        (
            "src/api.ts",
            "export * from './cycle'; export * from './data'; export { PUBLIC as VIEW } from './barrel';",
        ),
        ("src/cycle.ts", "export * from './api';"),
        (
            "src/barrel/index.ts",
            "export { REV as PUBLIC } from '../meta';",
        ),
        ("src/meta.ts", "export const REV: string = 'release';"),
        (
            "src/data.ts",
            "const internal = 1; export const TOKEN = 'token'; console.log(TOKEN);",
        ),
        (
            "src/decoy.ts",
            "export const TOKEN = 'shadow'; export const missing=1;",
        ),
        (
            "src/main.js",
            "import { KEY } from './bridge.js'; import label from './bridge.js'; console.log(KEY, label);",
        ),
        (
            "src/bridge.js",
            "export * from './values.js'; export { title as default } from './values.js';",
        ),
        (
            "src/values.js",
            "export const KEY=2; const title='sample'; export { title };",
        ),
    ]);
    p.check(
        "src/data.ts",
        "TOKEN",
        Intent::Declaration,
        &[("src/data.ts", "TOKEN =")],
    );
    for (name, path, token) in [
        ("version", "src/meta.ts", "REV:"),
        ("TOKEN", "src/data.ts", "TOKEN ="),
    ] {
        p.check("src/ui.tsx", name, Intent::Declaration, &[(path, token)]);
    }
    for name in ["internal", "missing"] {
        p.check("src/ui.tsx", name, Intent::Declaration, &[]);
    }
    p.check(
        "src/main.js",
        "KEY",
        Intent::Declaration,
        &[("src/values.js", "KEY=")],
    );
    p.check(
        "src/main.js",
        "label",
        Intent::Declaration,
        &[("src/values.js", "title=")],
    );
}

#[test]
fn typescript_method_implementation_resolves_receiver_through_barrel() {
    let p = Project::new(&[
        (
            "src/client.ts",
            "import type { Reader as Input } from './api'; export function run(reader: Input, key: string) { return reader.read(key); }",
        ),
        ("src/api/index.ts", "export * from './model';"),
        (
            "src/api/model.ts",
            "export interface Reader { read(key: string): string; } export class Memory implements Reader { read(k:string) { return k; } }",
        ),
        (
            "src/remote.ts",
            "import { Reader as Base } from './api/index.js'; class Remote implements Base { read(k:string) { return k; } }",
        ),
        (
            "src/wrong.ts",
            "import { Reader } from './api'; abstract class Wrong implements Reader { abstract read(k:string): string; } class Bad implements Reader { read(a:string,b:string){return a;} }",
        ),
        (
            "decoy.ts",
            "interface Reader {} class Wrong implements Reader { read(k:string){return k;} }",
        ),
    ]);
    let hits = [
        ("src/api/model.ts", "read(k:"),
        ("src/remote.ts", "read(k:"),
    ];
    p.check("src/client.ts", "read(key)", Intent::Implementations, &hits);
    p.check(
        "src/client.ts",
        "read(key)",
        Intent::Declaration,
        &[("src/api/model.ts", "read(key:")],
    );
    p.check(
        "src/api/model.ts",
        "read(key:",
        Intent::Implementations,
        &hits,
    );
}

#[test]
fn script_constants_only_refresh_script_files_and_never_index_local_values() {
    let p = Project::new(&[
        (
            "app.ts",
            "export const VALUE: string='1'; function f(){ const HIDDEN=1; }",
        ),
        ("view.tsx", "export const VALUE = 2;"),
        ("module.js", "export const VALUE = 3;"),
        ("other.py", "VALUE = 4"),
    ]);
    let root = p.dir.path();
    let db = root.join(".git/nav.db");
    drop(p.index);
    rusqlite::Connection::open(&db).unwrap().execute_batch("PRAGMA user_version=8; UPDATE symbol SET kind=1 WHERE name='VALUE' AND CAST(path AS TEXT) != 'other.py';").unwrap();
    assert!(open_index(&db, root).is_err());
    let mut writer = SymbolIndex::open(&db).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(
        writer
            .refresh(root, &SearchOptions::default(), &cancel)
            .unwrap()
            .indexed,
        3
    );
    assert_eq!(
        writer
            .refresh(root, &SearchOptions::default(), &cancel)
            .unwrap(),
        IndexUpdate::default()
    );
    let index = open_index(&db, root).unwrap();
    assert_eq!(
        index
            .find("VALUE", Some(SymbolKind::Definition), 10)
            .unwrap()
            .len(),
        4
    );
    assert!(
        index
            .find("HIDDEN", Some(SymbolKind::Definition), 10)
            .unwrap()
            .is_empty()
    );
}

mod vue;

mod members;
