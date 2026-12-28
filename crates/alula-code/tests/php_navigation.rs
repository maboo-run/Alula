use alula_code::{navigation::*, *};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

const ENTRY: &str = r#"<?php
namespace Front;
use Shop\Catalog as Books;
use Api\Lookup as Contract;
function view(?Contract $store) {
    $rows = Books::singleton()->fetch(1);
    $a = new Books();
    $a->fetch(2);
    $store?->fetch(3);
    (new \Other\Catalog())->fetch(4);
    Books::ping();
    $copy = Books::factory();
    $copy->fetch(5);
    $unknown->missing();
}
"#;
const CATALOG: &str = r#"<?php
namespace Shop;
use Api\Lookup as Base;
class Catalog extends Singleton implements Base {
    public function fetch(int $id) { return $id; }
    public static function ping() {}
    public static function factory(): \Data\Remote { return new \Data\Remote(); }
    public function again() { return $this->fetch(8); }
}
"#;
const API: &str = "<?php namespace Api;\ninterface Lookup {\n function fetch(int $id);\n}\n";
const REMOTE: &str = r#"<?php namespace Data;
interface Child extends \Api\Lookup {}
abstract class Adapter implements Child {
    abstract public function fetch(int $id);
}
class Remote extends Adapter {
    public function fetch(int $id, $extra = null) {}
}
"#;
struct Repo {
    tmp: tempfile::TempDir,
    files: Vec<PathBuf>,
    db: SymbolIndex,
}
impl Repo {
    fn new(extra: &[(&str, &str)]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        let mut files = vec![];
        for (name, text) in [
            ("entry.php",ENTRY),("catalog.php",CATALOG),("api.php",API),("data.php",REMOTE),
            ("base.php","<?php namespace Shop; class Singleton { public static function singleton() { return new static(); } }"),
            ("wrong.php",r#"<?php namespace Other;
interface Lookup { function fetch(int $id); }
class Catalog implements Lookup { public function fetch(int $id) {} public static function ping() {} }
function fetch($id) {}
// $c->fetch(9)
"#)
        ].into_iter().chain(extra.iter().copied()) {
            fs::write(root.join(name),text).unwrap();
            files.push(name.into());
        }
        let mut db = SymbolIndex::open(&root.join(".git/symbols.db")).unwrap();
        db.refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
            .unwrap();
        Self { tmp, db, files }
    }
    fn query(&self, indexed: bool, file: &str, needle: &str, intent: Intent) -> Resolution {
        let source = SourceId::project(self.tmp.path(), Path::new(file)).unwrap();
        let text = source.read(8192).unwrap();
        let (prefix, token) = needle.split_once('|').unwrap();
        let offset = text.find(&format!("{prefix}{token}")).unwrap() + prefix.len() + 1;
        resolve_with_files(
            indexed.then_some(&self.db),
            Query {
                source: &source,
                text: &text,
                offset,
                intent,
                cancel: &AtomicBool::new(false),
            },
            if indexed { &[] } else { &self.files },
        )
        .unwrap()
    }
    fn check(&self, file: &str, needle: &str, intent: Intent, expected: &[(&str, usize)]) {
        for indexed in [false, true] {
            let result = self.query(indexed, file, needle, intent);
            assert!(!result.truncated, "{needle} {result:?}");
            let mut locations = vec![];
            for t in &result.targets {
                let body = t.source.read(8192).unwrap();
                assert!(t.verify(&body));
                let at = t.position.offset(&body).unwrap();
                assert!(
                    body[at..]
                        .to_ascii_lowercase()
                        .starts_with(&result.name.to_ascii_lowercase())
                        || matches!((result.name.as_str(),&body[at..]), ("Lookup", dest) if dest.starts_with("Catalog") || dest.starts_with("Remote"))
                        || result.name == "Books" && body[at..].starts_with("Catalog"),
                    "{needle}: {t:?}"
                );
                locations.push((
                    t.source.git_path().unwrap().to_str().unwrap(),
                    t.position.row + 1,
                ));
            }
            locations.sort();
            assert_eq!(
                locations, expected,
                "{needle} {intent:?} indexed={indexed}: {result:?}"
            );
        }
    }
}
use Intent::*;
#[test]
fn php_factory_and_concrete_method_navigation() {
    let repo = Repo::new(&[]);
    for intent in [Implementations, Smart, Declaration] {
        for at in ["singleton()->|fetch", "$a->|fetch"] {
            repo.check("entry.php", at, intent, &[("catalog.php", 5)]);
        }
        repo.check("entry.php", "::|ping", intent, &[("catalog.php", 6)]);
        repo.check("entry.php", "Books::|singleton", intent, &[("base.php", 1)]);
        repo.check("entry.php", "$copy->|fetch", intent, &[("data.php", 7)]);
        repo.check(
            "entry.php",
            "Catalog())->|fetch",
            intent,
            &[("wrong.php", 3)],
        );
        repo.check(
            "catalog.php",
            "$this->|fetch",
            intent,
            &[("catalog.php", 5)],
        );
    }
}
#[test]
fn php_contract_calls_declarations_inheritance_and_references() {
    let repo = Repo::new(&[]);
    let methods = [("catalog.php", 5), ("data.php", 7)];
    repo.check("entry.php", "$store?->|fetch", Smart, &[("api.php", 3)]);
    repo.check("entry.php", "$store?->|fetch", Implementations, &methods);
    repo.check("api.php", "function |fetch", Implementations, &methods);
    repo.check(
        "api.php",
        "interface |Lookup",
        Implementations,
        &[("catalog.php", 4), ("data.php", 6)],
    );
    repo.check(
        "data.php",
        "abstract public function |fetch",
        Implementations,
        &[("data.php", 7)],
    );
    repo.check(
        "catalog.php",
        "function |fetch",
        Smart,
        &[("catalog.php", 8), ("entry.php", 6), ("entry.php", 8)],
    );
    repo.check(
        "api.php",
        "function |fetch",
        References,
        &[
            ("catalog.php", 8),
            ("entry.php", 6),
            ("entry.php", 8),
            ("entry.php", 9),
            ("entry.php", 13),
        ],
    );
}
#[test]
fn php_properties_trait_parent_alias_and_local_scopes() {
    let repo = Repo::new(&[(
        "model.php",
        r#"<?php namespace Shop;
trait Logging { public function write() {} }
class Model extends Catalog {
    use Logging;
    private ?\Api\Lookup $reader;
    function __construct(private Catalog $local) {}
    function run() {
        $this->reader?->fetch(1);
        $this->local->fetch(2);
        $this->write();
        parent::fetch(3);
        self::ping();
    }
}
function first(Catalog $item) { $item->fetch(1); }
function next(\Data\Remote $item) { $item->fetch(2); }
"#,
    )]);
    for (needle, file, row) in [
        ("local->|fetch", "catalog.php", 5),
        ("$this->|write", "model.php", 2),
        ("parent::|fetch", "catalog.php", 5),
        ("self::|ping", "catalog.php", 6),
        ("$item->|fetch(1)", "catalog.php", 5),
        ("$item->|fetch(2)", "data.php", 7),
    ] {
        repo.check("model.php", needle, Implementations, &[(file, row)]);
    }
    repo.check(
        "model.php",
        "reader?->|fetch",
        Declaration,
        &[("api.php", 3)],
    );
}
#[test]
fn php_unknown_types_do_not_turn_interface_stubs_or_other_owners_into_bodies() {
    let repo = Repo::new(&[(
        "plain.php",
        r#"<?php
class Simple { public function read() {} }
class EmptyType {}
interface Only { function missing(); }
EmptyType::read();
$untyped->read();
$untyped->missing();
"#,
    )]);
    repo.check("plain.php", "EmptyType::|read", Implementations, &[]);
    repo.check(
        "plain.php",
        "$untyped->|read",
        Implementations,
        &[("plain.php", 2)],
    );
    repo.check("plain.php", "$untyped->|missing", Implementations, &[]);
    repo.check("plain.php", "function |missing", Implementations, &[]);
}
#[test]
fn php_stale_index_refresh_and_removed_method() {
    let mut repo = Repo::new(&[]);
    let root = repo.tmp.path();
    fs::write(
        root.join("catalog.php"),
        CATALOG.replace("class Catalog", "\nclass Catalog"),
    )
    .unwrap();
    let result = repo.query(true, "entry.php", "$a->|fetch", Implementations);
    assert!(result.truncated && result.targets.is_empty(), "{result:?}");
    repo.db
        .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    repo.check(
        "entry.php",
        "$a->|fetch",
        Implementations,
        &[("catalog.php", 6)],
    );
    fs::remove_file(root.join("catalog.php")).unwrap();
    repo.db
        .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    assert!(
        repo.query(true, "entry.php", "$a->|fetch", Implementations)
            .targets
            .is_empty()
    );
}

#[test]
fn php_grouped_imports_legacy_factories_and_function_bodies() {
    let repo = Repo::new(&[(
        "tools.php",
        r#"<?php
namespace Utility {
    use Shop\{Catalog as Books, Singleton};
    class Maker {
        /** @return Books */
        static function fromDoc() { return build(); }
        static function make() { return new Books(); }
    }
    class Legacy extends External {
        function fetch($id) {}
    }
    function build() { return new Books(); }
    Maker::fromDoc()->fetch(1);
    Maker::make()->FETCH(2);
    Legacy::singleton()->fetch(3);
    Legacy::getInstance()->fetch(4);
    build();
}
namespace More {
    use Data\Remote as Books;
    (new Books())->fetch(5);
}
"#,
    )]);
    for (needle, path, line) in [
        ("fromDoc()->|fetch", "catalog.php", 5),
        ("make()->|FETCH", "catalog.php", 5),
        ("singleton()->|fetch", "tools.php", 10),
        ("getInstance()->|fetch", "tools.php", 10),
        ("    |build();", "tools.php", 12),
        ("Books())->|fetch(5)", "data.php", 7),
    ] {
        repo.check("tools.php", needle, Implementations, &[(path, line)]);
    }
    repo.check(
        "tools.php",
        "new |Books()",
        Declaration,
        &[("catalog.php", 4)],
    );
}
#[test]
fn php_contract_skips_incompatible_methods_and_deduplicates_inherited_bodies() {
    let repo = Repo::new(&[(
        "contracts.php",
        r#"<?php namespace Demo;
interface Reader { function read(int $id); }
class ParentType { public function read(int $id) {} }
class First extends ParentType implements Reader {}
class Second extends First {}
class Wrong implements Reader { public function read($id,$required) {} }
class PrivateOnly implements Reader { private function read(int $id) {} }
class StaticOnly implements Reader { static function read(int $id) {} }
class NoParams implements Reader { function read() {} }
class Variadic implements Reader { function read(...$keys) {} }
class Missing implements Reader {}
interface A extends B { function absent(); }
interface B extends A {}
"#,
    )]);
    repo.check(
        "contracts.php",
        "Reader { function |read",
        Implementations,
        &[("contracts.php", 3), ("contracts.php", 10)],
    );
    repo.check("contracts.php", "function |absent", Implementations, &[]);
}
#[test]
fn php_version_five_snapshot_refreshes_php_and_preserves_unaffected_languages() {
    let repo = Repo::new(&[("untouched.rs", "fn foo() {}\n")]);
    let root = repo.tmp.path();
    let db_path = root.join(".git/symbols.db");
    let old = rusqlite::Connection::open(&db_path).unwrap();
    old.execute_batch("DROP TABLE php_lookup; PRAGMA user_version=5;")
        .unwrap();
    drop(old);
    assert!(open_index(&db_path, root).is_err());
    let mut writer = SymbolIndex::open(&db_path).unwrap();
    let cancel = AtomicBool::new(false);
    let update = writer
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    assert_eq!(update.indexed, repo.files.len() - 1);
    assert_eq!(
        writer
            .refresh(root, &SearchOptions::default(), &cancel)
            .unwrap(),
        IndexUpdate::default()
    );
    let repo = Repo {
        db: open_index(&db_path, root).unwrap(),
        ..repo
    };
    repo.check(
        "entry.php",
        "singleton()->|fetch",
        Implementations,
        &[("catalog.php", 5)],
    );
}
#[test]
fn php_duplicate_qualified_types_offer_both_paths_and_respect_unsaved_source() {
    let repo = Repo::new(&[("copy.php", CATALOG)]);
    repo.check(
        "entry.php",
        "$a->|fetch",
        Implementations,
        &[("catalog.php", 5), ("copy.php", 5)],
    );
    let id = SourceId::project(repo.tmp.path(), Path::new("entry.php")).unwrap();
    let text = r#"<?php
class Inline { function fetch(int $id) {} }
(new Inline())->fetch(1);
"#;
    let result = resolve(
        Some(&repo.db),
        Query {
            source: &id,
            text,
            offset: text.rfind("fetch").unwrap(),
            intent: Implementations,
            cancel: &AtomicBool::new(false),
        },
    )
    .unwrap();
    assert_eq!(result.targets.len(), 1);
    assert_eq!(result.targets[0].source, id);
    assert!(result.targets[0].verify(text));
    assert_eq!(result.targets[0].position.offset(text), text.find("fetch"));
}

#[test]
fn php_large_name_collision_set_stays_with_selected_type_and_checks_roles() {
    let noise: Vec<_> = (0..210)
        .map(|i| {
            (
                format!("noise{i}.php"),
                format!("<?php namespace Noise{i}; class Catalog {{ function fetch($id) {{}} }}"),
            )
        })
        .collect();
    let files: Vec<_> = noise
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let repo = Repo::new(&files);
    repo.check(
        "entry.php",
        "singleton()->|fetch",
        Implementations,
        &[("catalog.php", 5)],
    );
    for indexed in [false, true] {
        let call = repo.query(indexed, "entry.php", "$store?->|fetch", Smart);
        assert_eq!(call.targets[0].role, Role::Interface);
        let result = repo.query(indexed, "entry.php", "$store?->|fetch", Implementations);
        assert_eq!(result.targets.len(), 2);
        assert!(
            result
                .targets
                .iter()
                .all(|t| t.role == Role::Implementation && t.evidence == Evidence::Package)
        );
    }
}

#[test]
fn php_chains_do_not_guess_an_unrelated_body_after_a_missing_link() {
    let repo = Repo::new(&[(
        "scope.php",
        r#"<?php
class EmptyType {}
class Other { function unrelated() {} }
EmptyType::doesNotExist()->unrelated();
EmptyType::singleton()->unrelated();
class Builder {
    static function make(): self { return new self(); }
    function asBook(): \Shop\Catalog { return new \Shop\Catalog(); }
}
Builder::make()->asBook()->fetch(1);
"#,
    )]);
    repo.check(
        "scope.php",
        "doesNotExist()->|unrelated",
        Implementations,
        &[],
    );
    repo.check("scope.php", "singleton()->|unrelated", Implementations, &[]);
    repo.check(
        "scope.php",
        "asBook()->|fetch",
        Implementations,
        &[("catalog.php", 5)],
    );
}

#[test]
fn php_docblock_receivers_and_explicit_non_object_factory() {
    let repo = Repo::new(&[(
        "hints.php",
        r#"<?php
namespace Demo;
use Shop\Catalog as Books;
class Service {
    /** @var Books */
    private $books;
    function run($local) {
        $this->books->fetch(1);
        /** @var \Data\Remote $local */
        $local->fetch(2);
        $local = new Books();
        $local->fetch(3);
    }
}
class Bag {
    static function singleton(): array { return []; }
    function fetch($key) {}
}
Bag::singleton()->fetch(4);
"#,
    )]);
    for (needle, path, line) in [
        ("books->|fetch", "catalog.php", 5),
        ("$local->|fetch(2)", "data.php", 7),
        ("$local->|fetch(3)", "catalog.php", 5),
    ] {
        repo.check("hints.php", needle, Implementations, &[(path, line)]);
    }
    repo.check("hints.php", "singleton()->|fetch", Implementations, &[]);
}

#[test]
fn php_local_variables_use_function_scope_before_index_or_server() {
    let text = r#"<?php
class Example {
    function previous($cond) { return $cond; }
    function read($cond = [], ...$fields) {
        $cond['filter'] = true;
        $size = $cond['size'];
        $f = function ($cond) { return $cond; };
        // $cond
        logIt('$cond', Foo::$cond);
        foreach ($fields as $key => $value) {
            $size += $value;
        }
        return $size;
    }
}
"#;
    let repo = Repo::new(&[("local.php", text)]);
    let file = "local.php";
    repo.check(file, "= |$cond['size']", Smart, &[(file, 4)]);
    repo.check(file, "read(|$cond", Smart, &[(file, 5), (file, 6)]);
    repo.check(file, "return |$size", Smart, &[(file, 6)]);
    repo.check(file, "foreach (|$fields", Declaration, &[(file, 4)]);
    repo.check(file, "+= |$value", Smart, &[(file, 10)]);
    repo.check(
        file,
        "function ($cond) { return |$cond",
        Smart,
        &[(file, 7)],
    );
    let id = SourceId::project(repo.tmp.path(), Path::new(file)).unwrap();
    let client = lsp::Client::new([("php".into(), "/missing/server".into())].into(), 1);
    let result = resolve_with_server(
        None,
        Query {
            source: &id,
            text,
            offset: text.find("$cond['size']").unwrap(),
            intent: Smart,
            cancel: &AtomicBool::new(false),
        },
        &vec![PathBuf::from("absent.php"); 8300],
        Default::default(),
        Some(&client),
    )
    .unwrap();
    assert!(result.server.is_none() && !result.truncated);
    assert_eq!(result.targets.len(), 1);
    assert_eq!(result.targets[0].evidence, Evidence::Document);
    assert_eq!(
        result.targets[0].position.offset(text),
        text.find("$cond =")
    );
}

#[test]
fn scan_file_limit_matches_php_navigation_and_text_search_with_or_without_index() {
    let large = format!(
        "<?php\n//{}\nclass Handler {{ static function processInput() {{}} }}\n",
        "a".repeat(2 * 1024 * 1024)
    );
    let caller = "<?php Handler::processInput();";
    let repo = Repo::new(&[("handler.php", &large), ("call.php", caller)]);
    let src = SourceId::project(repo.tmp.path(), Path::new("call.php")).unwrap();
    let cancel = AtomicBool::new(false);
    for mib in [2, 4] {
        let options = SearchOptions {
            max_file_bytes: scan_file_bytes(mib),
            ..Default::default()
        };
        let hits = search(repo.tmp.path(), "processInput", &options, &cancel).unwrap();
        assert_eq!(
            hits.iter().any(|h| h.path == Path::new("handler.php")),
            mib == 4
        );
        for index in [None, Some(&repo.db)] {
            let result = resolve_with_scan_limit(
                index,
                Query {
                    source: &src,
                    text: caller,
                    offset: caller.find("processInput").unwrap(),
                    intent: Smart,
                    cancel: &cancel,
                },
                &repo.files,
                Default::default(),
                &Default::default(),
                None,
                mib,
            )
            .unwrap();
            assert_eq!(result.targets.len(), usize::from(mib == 4), "{result:?}");
            if let Some(t) = result.targets.first() {
                assert_eq!(t.source.path(), Path::new("handler.php"));
                assert_eq!(t.position.offset(&large), large.find("processInput"));
            }
        }
    }
}

#[test]
fn composer_psr4_inherited_factory_is_a_verified_read_only_target() {
    let repo = Repo::new(&[
        (".gitignore", "vendor/\n"),
        (
            "caller.php",
            r#"<?php namespace Checkout;
use App\Item as Product;
Product::singleton()->save();
"#,
        ),
        (
            "model.php",
            r#"<?php namespace App;
use Data\Record;
class Item extends Record {}
"#,
        ),
        (
            "record.php",
            r#"<?php namespace Data;
use Framework\Store\Adapter as ParentStore;
class Record extends ParentStore { function save() {} }
"#,
        ),
    ]);
    let root = repo.tmp.path();
    let dep = root.join("vendor/acme/store");
    fs::create_dir_all(dep.join("lib/Store")).unwrap();
    fs::create_dir_all(root.join("vendor/composer")).unwrap();
    let manifest =
        r#"{"name":"acme/store","autoload":{"psr-4":{"Framework\\":["missing","lib/"]}}}"#;
    fs::write(dep.join("composer.json"), manifest).unwrap();
    fs::write(
        root.join("vendor/composer/installed.json"),
        format!(r#"{{"packages":[{manifest}]}}"#),
    )
    .unwrap();
    fs::write(
        dep.join("lib/Store/Adapter.php"),
        r#"<?php namespace Framework\Store;
use Framework\Noise, Framework\AbstractRecord;
class Adapter extends AbstractRecord {}
"#,
    )
    .unwrap();
    let base = "<?php namespace Framework;\nabstract class AbstractRecord {\n /** @return static */\n public static function singleton() {return new static();}\n}\n";
    fs::write(dep.join("lib/AbstractRecord.php"), base).unwrap();
    for indexed in [false, true] {
        for intent in [Smart, Declaration, Implementations] {
            let r = repo.query(indexed, "caller.php", "Product::|singleton", intent);
            assert_eq!(r.targets.len(), 1, "{r:?}");
            let t = &r.targets[0];
            assert_eq!(t.source.git_path(), None);
            assert_eq!(t.source.root(), dep.canonicalize().unwrap());
            assert_eq!(t.source.path(), Path::new("lib/AbstractRecord.php"));
            assert_eq!(t.position.offset(base), base.find("singleton"));
            assert_eq!(t.source.read(4096).unwrap(), base);
            assert!(t.verify(base));
        }
    }
    repo.check(
        "caller.php",
        "singleton()->|save",
        Smart,
        &[("record.php", 3)],
    );
    fs::write(
        dep.join("lib/AbstractRecord.php"),
        base.replace("namespace Framework", "namespace Other"),
    )
    .unwrap();
    for indexed in [false, true] {
        assert!(
            repo.query(indexed, "caller.php", "Product::|singleton", Smart)
                .targets
                .is_empty()
        );
    }
}

#[test]
fn composer_psr4_tracked_package_keeps_dependency_identity() {
    let mut repo = Repo::new(&[("main.php", "<?php \\Lib\\Store::open();")]);
    let root = repo.tmp.path();
    let folder = root.join("vendor/example/storage");
    fs::create_dir_all(folder.join("src")).unwrap();
    fs::write(
        folder.join("composer.json"),
        r#"{"name":"example/storage","autoload":{"psr-4":{"Lib\\":"src/"}}}"#,
    )
    .unwrap();
    let path = PathBuf::from("vendor/example/storage/src/Store.php");
    let base = "<?php namespace Lib; class Store { public static function open() {} }";
    fs::write(root.join(&path), base).unwrap();
    repo.files.push(path);
    repo.db
        .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
        .unwrap();
    for indexed in [false, true] {
        let r = repo.query(indexed, "main.php", "Store::|open", Smart);
        assert_eq!(r.targets.len(), 1, "{r:?}");
        let t = &r.targets[0];
        assert_eq!(t.source.git_path(), None);
        assert_eq!(t.source.root(), folder.canonicalize().unwrap());
        assert_eq!(t.source.path(), Path::new("src/Store.php"));
        assert_eq!(t.position.offset(base), base.find("open"));
        assert!(t.verify(base));
    }
}

#[cfg(unix)]
#[test]
fn composer_psr4_ignores_misdirected_paths_and_unverified_sources() {
    let repo = Repo::new(&[
        (".gitignore", "vendor/\n"),
        ("main.php", "<?php \\Lib\\Service::open();"),
    ]);
    let root = repo.tmp.path();
    let folder = root.join("vendor/example/service");
    fs::create_dir_all(folder.join("src")).unwrap();
    fs::create_dir_all(folder.join("copy")).unwrap();
    let source = "<?php namespace Lib; class Service { public static function open() {} }";
    fs::write(folder.join("Service.php"), source).unwrap();
    fs::write(folder.join("copy/Service.php"), source).unwrap();
    std::os::unix::fs::symlink("../Service.php", folder.join("src/Service.php")).unwrap();
    for (name, path) in [
        ("example/service", "src/"),
        ("example/service", "src/../"),
        ("example/other", "copy/"),
    ] {
        fs::write(
            folder.join("composer.json"),
            format!(r#"{{"name":"{name}","autoload":{{"psr-4":{{"Lib\\":"{path}"}}}}}}"#),
        )
        .unwrap();
        for indexed in [false, true] {
            let r = repo.query(indexed, "main.php", "Service::|open", Smart);
            assert!(r.targets.is_empty(), "{r:?}");
        }
    }
}
