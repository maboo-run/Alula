#[path = "../../../tests/support/language_lab.rs"]
mod lab;
use alula_code::{navigation::*, *};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

#[test]
fn source_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let mut failures = Vec::new();
    for p in lab::PROJECTS {
        let root = tmp.path().join(p.language);
        p.write(&root);
        let (entry, text) = p.files[0];
        let (dest, body) = p.files[1];
        let path = Path::new(entry);
        let id = SourceId::project(&root, path).unwrap();
        let opts = SearchOptions::default();
        let files = list_files(&root, 100).unwrap();
        assert_eq!(LanguageId::detect(path).editor(), p.language);
        for &(f, t) in &p.files[..2] {
            let tokens = highlight(Path::new(f), t).unwrap();
            assert!(
                tokens.len() >= 3 && tokens.iter().all(|h| t.get(h.range.clone()).is_some()),
                "{f}"
            );
        }
        let offset = text.rfind(p.call).unwrap();
        let row = text[..offset].lines().count();
        assert!(
            search(&root, p.call, &opts, &cancel)
                .unwrap()
                .iter()
                .any(|hit| hit.path == path && hit.line == row),
            "{entry}"
        );
        let mut index = SymbolIndex::open(&tmp.path().join(format!("{}.db", p.language))).unwrap();
        assert!(index.refresh(&root, &opts, &cancel).unwrap().indexed >= 2);
        if !index
            .find(p.definition, Some(SymbolKind::Definition), 10)
            .unwrap()
            .iter()
            .any(|s| s.path == Path::new(dest))
        {
            failures.push(format!("{entry}: not indexed {}", p.definition));
        }
        for db in [None, Some(&index)] {
            let result = resolve_with_files(
                db,
                Query {
                    source: &id,
                    text,
                    offset,
                    intent: Intent::Smart,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap();
            if result.targets.len() != 1
                || !result.targets.iter().any(|t| {
                    t.source.path() == Path::new(dest)
                        && t.verify(body)
                        && body[t.position.offset(body).unwrap()..].starts_with(p.definition)
                })
            {
                failures.push(format!(
                    "{entry} indexed={} {:?}",
                    db.is_some(),
                    result.targets
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn implementation_calls() {
    let temp = tempfile::tempdir().unwrap();
    let mut failures = vec![];
    for p in lab::PROJECTS {
        let root = temp.path().join(p.language);
        p.write(&root);
        let mut index = SymbolIndex::open(&temp.path().join(format!("{}.db", p.language))).unwrap();
        index
            .refresh(&root, &SearchOptions::default(), &AtomicBool::new(false))
            .unwrap();
        for db in [None, Some(&index)] {
            if !implementation_call(p, &root, db, None) {
                failures.push((p.language, db.is_some()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn implementation_skips_stubs_unrelated_owners_and_unpaired_sources() {
    let root = tempfile::tempdir().unwrap();
    assert!(
        Command::new("git")
            .current_dir(root.path())
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.path().join("price.h"), "int price(void);").unwrap();
    fs::write(root.path().join("price.c"), "int price(void) { return 2; }").unwrap();
    for (file, text) in [
        (
            "main.c",
            "#include \"price.h\"\nint main(void) { return price(); }",
        ),
        ("main.py", "def price(): ...\nprint(price())\n"),
        ("main.ts", "declare function price(): number;\nprice();"),
        (
            "main.rs",
            "struct Cart; impl Cart { fn price() {} } fn main() { price(); }",
        ),
        ("main.js", "function price() {}\ncart.price();"),
        (
            "Main.java",
            "class Cart { int price(){return 0;} } class Main { int run(Other c){return c.price();} }",
        ),
    ] {
        fs::write(root.path().join(file), text).unwrap();
        let source = SourceId::project(root.path(), Path::new(file)).unwrap();
        let result = resolve_with_files(
            None,
            Query {
                source: &source,
                text,
                offset: text.rfind("price").unwrap(),
                intent: Intent::Implementations,
                cancel: &AtomicBool::new(false),
            },
            &list_files(root.path(), 100).unwrap(),
        );
        assert!(
            result.as_ref().is_ok_and(|r| r.targets.is_empty()),
            "{file}: {result:?}"
        );
    }
}

fn implementation_call(
    p: &lab::Project,
    root: &Path,
    index: Option<&SymbolIndex>,
    server: Option<&lsp::Client>,
) -> bool {
    let (src, text) = p.files[0];
    let (call, dest, body, offset) = p.implementation_call();
    let source = SourceId::project(root, Path::new(src)).unwrap();
    let files = list_files(root, 100).unwrap();
    let start = std::time::Instant::now();
    let result = resolve_with_server(
        index,
        Query {
            source: &source,
            text,
            offset: text.rfind(call).unwrap(),
            intent: Intent::Implementations,
            cancel: &AtomicBool::new(false),
        },
        &files,
        Default::default(),
        server,
    );
    let hit = result.as_ref().is_ok_and(|r| {
        matches!(r.targets.as_slice(), [t]
        if t.source.git_path() == Some(Path::new(dest)) && t.verify(body)
            && t.position.offset(body) == Some(offset)
            && (server.is_none() || t.evidence == Evidence::LanguageServer
                || (p.language == "c" && t.evidence == Evidence::Package
                    && r.server.as_ref().is_some_and(|report| matches!(report.phase, lsp::Phase::Empty)))))
    });
    eprintln!(
        "{src} implementation {call} hit={hit} {:?} {:?} {:?}",
        start.elapsed(),
        server.map(lsp::Client::status),
        result.map(|r| r
            .targets
            .into_iter()
            .map(|t| (t.source.path().to_owned(), t.position, t.evidence))
            .collect::<Vec<_>>())
    );
    hit
}

#[test]
#[ignore = "requires installed language servers"]
fn live_servers_first_implementation() {
    let temp = tempfile::tempdir().unwrap();
    let mut failures = vec![];
    for p in lab::PROJECTS {
        if std::env::var("ALULA_ONLY").is_ok_and(|v| !v.split(',').any(|l| l == p.language)) {
            continue;
        }
        let root = temp.path().join(p.language);
        p.write(&root);
        let (file, _) = p.files[0];
        let text = match p.language {
            "java" => {
                "public class Main { private int calc() { return 1; } int run() { return calc(); } }"
            }
            "php" => {
                "<?php\nclass Cart { private function calc() { return 1; } function run() { return $this->calc(); } }"
            }
            "c" => "static int calc(void) { return 1; }\nint main(void) { return calc(); }",
            "python" => {
                "class Cart:\n    def calc(self): return 1\n    def run(self): return self.calc()\n"
            }
            "rust" => {
                "struct Cart;\nimpl Cart { fn calc(&self) -> i32 { 1 } }\nfn main() { Cart.calc(); }"
            }
            "go" => {
                "package main\ntype Cart struct{}\nfunc (Cart) calc() int { return 1 }\nfunc main() { Cart{}.calc() }"
            }
            _ => "class Cart { calc() { return 1; } }\nnew Cart().calc();",
        };
        fs::write(root.join(file), text).unwrap();
        let source = SourceId::project(&root, Path::new(file)).unwrap();
        let server = lsp::Client::new(Default::default(), 10);
        let result = resolve_with_server(
            None,
            Query {
                source: &source,
                text,
                offset: text.rfind("calc").unwrap(),
                intent: Intent::Implementations,
                cancel: &AtomicBool::new(false),
            },
            &list_files(&root, 100).unwrap(),
            Default::default(),
            Some(&server),
        );
        eprintln!(
            "{file} first implementation: {} {result:?}",
            server.status()
        );
        if !result.is_ok_and(|r| {
            matches!(r.targets.as_slice(), [t]
            if t.source == source && t.evidence == Evidence::LanguageServer
            && t.verify(text) && t.position.offset(text) == text.find("calc"))
        }) {
            failures.push(file);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "creates persistent repositories under a new ALULA_LAB directory"]
fn create_projects() {
    let dir = PathBuf::from(std::env::var_os("ALULA_LAB").unwrap());
    fs::create_dir(&dir).unwrap();
    let mut readme = String::from(
        "# Alula 多语言样例\n\n逐个打开下列子目录。用 ⌘ 点击入口中的调用，再比较 main 和 feature/discount。orders.json 含长列表。\n\n|项目|入口|调用|目标|\n|---|---|---|---|\n",
    );
    for p in lab::PROJECTS {
        let root = dir.join(p.language);
        p.write(&root);
        let git = |args: &[&str], author: &str, date: &str| {
            assert!(
                Command::new("git")
                    .current_dir(&root)
                    .env("GIT_AUTHOR_NAME", author)
                    .env("GIT_COMMITTER_NAME", author)
                    .env("GIT_AUTHOR_EMAIL", "lab@example.invalid")
                    .env("GIT_COMMITTER_EMAIL", "lab@example.invalid")
                    .env("GIT_AUTHOR_DATE", date)
                    .env("GIT_COMMITTER_DATE", date)
                    .args([
                        "-c",
                        "core.hooksPath=/dev/null",
                        "-c",
                        "commit.gpgSign=false"
                    ])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        let (entry, text) = p.files[0];
        let (dest, body) = p.files[1];
        readme.push_str(&format!(
            "|[{}]({}/)|{entry}|{}|{dest} · {}|\n",
            p.language, p.language, p.call, p.definition
        ));
        let orders = |rate: usize| {
            format!(
                "[\n{}\n]\n",
                (1..=240)
                    .map(|i| format!(
                        "  {{\"order\": {i}, \"cents\": {}, \"rate\": {}}}",
                        i * 120,
                        if i % 41 == 0 { rate } else { 100 }
                    ))
                    .collect::<Vec<_>>()
                    .join(",\n")
            )
        };
        for (stage, author, date, title) in [
            (0, "Lin", "2024-02-14T09:00:00+0800", "Initial cart"),
            (1, "Ari", "2026-10-01T10:00:00+0800", "Add member rule"),
            (
                2,
                "Bo",
                "2026-12-16T11:00:00+0800",
                "Apply discount at checkout",
            ),
        ] {
            if stage == 1 {
                git(&["switch", "-qc", "feature/discount"], author, date);
            }
            fs::write(root.join("orders.json"), orders(100 - stage * 5)).unwrap();
            fs::write(
                root.join(entry),
                text.replace("360", if stage == 2 { "360" } else { "320" })
                    .replace("240", if stage == 2 { "240" } else { "200" }),
            )
            .unwrap();
            fs::write(
                root.join(dest),
                if stage == 0 {
                    body.replace("90", "95")
                        .replace("100", "110")
                        .replace("0.9", "0.8")
                } else {
                    body.to_owned()
                },
            )
            .unwrap();
            git(&["add", "."], author, date);
            git(&["commit", "-qm", title], author, date);
        }
    }
    fs::write(dir.join("README.md"), readme).unwrap();
}

#[test]
#[ignore = "requires installed language servers and trusted ALULA_LAB repositories"]
fn live_servers() {
    let dir = PathBuf::from(std::env::var_os("ALULA_LAB").unwrap());
    let cancel = AtomicBool::new(false);
    let mut failures = vec![];
    for p in lab::PROJECTS {
        if std::env::var("ALULA_ONLY").is_ok_and(|v| !v.split(',').any(|l| l == p.language)) {
            continue;
        }
        let root = dir.join(p.language);
        let (entry, text) = p.files[0];
        let (dest, _) = p.files[1];
        let id = SourceId::project(&root, Path::new(entry)).unwrap();
        let key = if p.language == "tsx" {
            "typescript"
        } else {
            p.language
        };
        let commands = std::env::var(format!("ALULA_LSP_{}", key.to_ascii_uppercase()))
            .ok()
            .map(|v| (key.to_string(), v))
            .into_iter()
            .collect();
        let server = lsp::Client::new(commands, 10);
        let files = list_files(&root, 100).unwrap();
        let mut pid = None;
        for attempt in ["cold", "warm"] {
            let start = std::time::Instant::now();
            let result = resolve_with_server(
                None,
                Query {
                    source: &id,
                    text,
                    offset: text.rfind(p.call).unwrap(),
                    intent: Intent::Declaration,
                    cancel: &cancel,
                },
                &files,
                Default::default(),
                Some(&server),
            )
            .unwrap();
            eprintln!(
                "{entry} {attempt} {:?}: {} {:?}",
                start.elapsed(),
                server.status(),
                result
                    .targets
                    .iter()
                    .map(|t| (t.source.path(), t.position))
                    .collect::<Vec<_>>()
            );
            let body = p.files[1].1;
            if !result.targets.iter().any(|t| {
                t.evidence == Evidence::LanguageServer
                    && t.source.git_path() == Some(Path::new(dest))
                    && t.verify(body)
                    && body[t.position.offset(body).unwrap()..].starts_with(p.definition)
            }) {
                failures.push(entry);
                break;
            }
            let current = server.process_id().unwrap();
            assert_eq!(*pid.get_or_insert(current), current, "{entry}");
        }
        if failures.last() == Some(&entry) {
            continue;
        }
        if !implementation_call(p, &root, None, Some(&server)) {
            failures.push(entry);
        }
        if p.language == "javascript" {
            let (file, jsx) = p.files[2];
            let source = SourceId::project(&root, Path::new(file)).unwrap();
            let hit = resolve_with_server(
                None,
                Query {
                    source: &source,
                    text: jsx,
                    offset: jsx.rfind(p.definition).unwrap(),
                    intent: Intent::Declaration,
                    cancel: &cancel,
                },
                &files,
                Default::default(),
                Some(&server),
            )
            .unwrap();
            assert!(
                hit.targets
                    .iter()
                    .any(|t| t.evidence == Evidence::LanguageServer
                        && t.source.path() == Path::new(dest)
                        && t.verify(p.files[1].1)
                        && p.files[1].1[t.position.offset(p.files[1].1).unwrap()..]
                            .starts_with(p.definition)),
                "{file}: {hit:?}"
            );
            eprintln!("{file}: {}", server.status());
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let bytes = server.peak_bytes().unwrap();
            eprintln!("{entry} group peak {:.1} MiB", bytes as f64 / 1048576.);
            assert!(bytes > 0 && bytes <= 2048 * 1048576);
        }
        let contract = match p.language {
            "java" => "src/shop/Discount.java",
            "typescript" => "cart.ts",
            "rust" => "src/cart.rs",
            "go" => "cart/cart.go",
            _ => continue,
        };
        let source = SourceId::project(&root, Path::new(contract)).unwrap();
        let body = fs::read_to_string(root.join(contract)).unwrap();
        let implementations = resolve_with_server(
            None,
            Query {
                source: &source,
                text: &body,
                offset: body.find("Discount").unwrap(),
                intent: Intent::Implementations,
                cancel: &cancel,
            },
            &list_files(&root, 100).unwrap(),
            Default::default(),
            Some(&server),
        )
        .unwrap();
        eprintln!(
            "{contract} implementation: {} {:?}",
            server.status(),
            implementations
                .targets
                .iter()
                .map(|t| &t.line)
                .collect::<Vec<_>>()
        );
        if !implementations.targets.iter().any(|t| {
            t.evidence == Evidence::LanguageServer
                && t.source.path() == Path::new(dest)
                && t.line.contains("Member")
        }) {
            failures.push(contract);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn explicit_contracts_have_implementation_targets_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    for (lang, contract, implementation) in [
        ("java", "src/shop/Discount.java", "src/shop/Member.java"),
        ("typescript", "cart.ts", "cart.ts"),
        ("rust", "src/cart.rs", "src/cart.rs"),
        ("php", "src/Member.php", "src/Member.php"),
    ] {
        let p = lab::PROJECTS.iter().find(|p| p.language == lang).unwrap();
        let root = tmp.path().join(lang);
        p.write(&root);
        let files = list_files(&root, 100).unwrap();
        let text = fs::read_to_string(root.join(contract)).unwrap();
        let id = SourceId::project(&root, Path::new(contract)).unwrap();
        let mut db = SymbolIndex::open(&tmp.path().join(format!("{lang}.db"))).unwrap();
        db.refresh(&root, &SearchOptions::default(), &cancel)
            .unwrap();
        for index in [None, Some(&db)] {
            let result = resolve_with_files(
                index,
                Query {
                    source: &id,
                    text: &text,
                    offset: text.find("Discount").unwrap(),
                    intent: Intent::Implementations,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap();
            assert_eq!(result.targets.len(), 1, "{lang}: {result:?}");
            let t = &result.targets[0];
            assert_eq!(t.source.path(), Path::new(implementation));
            let body = fs::read_to_string(root.join(implementation)).unwrap();
            assert!(body[t.position.offset(&body).unwrap()..].starts_with("Member"));
        }
    }
}

#[test]
fn php_variables_keep_the_sigil_and_javascript_default_imports_follow_the_export() {
    let tmp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    for (file, body, name, target) in [
        (
            "main.php",
            "<?php\n$amount = 100;\necho $amount;\n",
            "$amount",
            "$amount = 100;",
        ),
        (
            "app.jsx",
            "import Badge from './view.jsx';\nconst app = <Badge />;",
            "Badge",
            "export default function Label() { return <button />; }",
        ),
    ] {
        std::fs::write(tmp.path().join("view.jsx"), target).unwrap();
        let source = SourceId::project(tmp.path(), Path::new(file)).unwrap();
        let result = resolve(
            None,
            Query {
                source: &source,
                text: body,
                offset: body.rfind(name).unwrap() + 2,
                intent: Intent::Declaration,
                cancel: &cancel,
            },
        )
        .unwrap();
        assert_eq!(result.targets.len(), 1, "{file}");
        assert_eq!(result.targets[0].line, target);
    }
}

#[path = "../../../tests/support/advanced_lab.rs"]
mod advanced;

#[test]
fn advanced_checkout_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let opts = SearchOptions::default();
    let saved = std::env::var_os("ALULA_ADVANCED").map(PathBuf::from);
    for (p, second) in advanced::PROJECTS {
        let root = saved.as_deref().unwrap_or(tmp.path()).join(p.language);
        if saved.is_none() {
            p.write(&root);
        }
        let files = list_files(&root, 100).unwrap();
        let mut sources = 0;
        for &(file, body) in p.files {
            let path = Path::new(file);
            assert!(files.iter().any(|f| f == path), "{file}");
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), body);
            if LanguageId::detect(path).editor() == p.language {
                sources += 1;
                if !body.is_empty() {
                    let tokens = highlight(path, body).unwrap();
                    assert!(
                        !tokens.is_empty()
                            && tokens.iter().all(|t| body.get(t.range.clone()).is_some()),
                        "{file}"
                    );
                }
            }
        }
        let check_routes = |db: Option<&SymbolIndex>| {
            let lookup = |i: usize, name, intent| {
                let (file, text) = p.files[i];
                let source = SourceId::project(&root, Path::new(file)).unwrap();
                let offset = text.rfind(name).unwrap();
                let query = Query {
                    source: &source,
                    text,
                    offset,
                    intent,
                    cancel: &cancel,
                };
                let result = resolve_with_files(db, query, &files).unwrap();
                assert!(!result.truncated, "{file}: {result:?}");
                result.targets
            };
            for (i, call, definition) in [(0, p.call, p.definition), (1, *second, *second)] {
                let (file, text) = p.files[i];
                let (dest, body) = p.files[i + 1];
                let targets = lookup(i, call, Intent::Smart);
                assert_eq!(targets.len(), 1, "{file}: {targets:?}");
                let target = &targets[0];
                assert_eq!(target.source.git_path(), Some(Path::new(dest)), "{file}");
                assert!(target.verify(body));
                assert_eq!(
                    target.position.offset(body),
                    body.find(definition),
                    "{file}"
                );
                if let Some(db) = db {
                    let defs = db
                        .find(definition, Some(SymbolKind::Definition), 10)
                        .unwrap();
                    assert!(
                        defs.iter().any(|s| s.path == Path::new(dest)
                            && (s.line, s.column)
                                == (target.position.row + 1, target.position.byte + 1)),
                        "{defs:?}"
                    );
                    assert!(
                        defs.iter()
                            .any(|s| s.path.to_string_lossy().contains("legacy")),
                        "{defs:?}"
                    );
                    assert!(
                        search(&root, call, &opts, &cancel)
                            .unwrap()
                            .iter()
                            .any(|h| h.path == Path::new(file)
                                && h.revision == Some(Revision::of(text))
                                && Position::from_search(text, h.line, h.column)
                                    .and_then(|pos| pos.offset(text))
                                    == text.rfind(call)),
                        "{file}"
                    );
                }
            }
            if matches!(p.language, "go" | "typescript" | "rust" | "php") {
                let targets = lookup(3, "Discount", Intent::Implementations);
                assert_eq!(targets.len(), 2, "{}: {targets:?}", p.language);
                for (idx, name) in [(4, "Member"), (5, "Voucher")] {
                    let (file, body) = p.files[idx];
                    assert!(
                        targets
                            .iter()
                            .any(|t| t.source.git_path() == Some(Path::new(file))
                                && t.verify(body)
                                && body[t.position.offset(body).unwrap()..].starts_with(name)),
                        "{file}: {targets:?}"
                    );
                }
            }
        };
        check_routes(None);
        let db_path = tmp.path().join(format!("{}.db", p.language));
        let mut writer = SymbolIndex::open(&db_path).unwrap();
        let cold = writer.refresh(&root, &opts, &cancel).unwrap();
        assert!(cold.indexed >= sources);
        assert_eq!(
            writer.refresh(&root, &opts, &cancel).unwrap(),
            IndexUpdate::default()
        );
        eprintln!("{} indexed={} unchanged=0", p.language, cold.indexed);
        check_routes(Some(&SymbolIndex::open_snapshot(&db_path, &root).unwrap()));
        if saved.is_none() {
            let (file, body) = p.files[2];
            let before = writer
                .find(second, Some(SymbolKind::Definition), 10)
                .unwrap();
            fs::write(root.join(file), format!("\n{body}")).unwrap();
            assert_eq!(
                writer.refresh(&root, &opts, &cancel).unwrap(),
                IndexUpdate {
                    indexed: 1,
                    removed: 0
                }
            );
            let after = writer
                .find(second, Some(SymbolKind::Definition), 10)
                .unwrap();
            let line = |symbols: &[Symbol]| {
                symbols
                    .iter()
                    .find(|s| s.path == Path::new(file))
                    .unwrap()
                    .line
            };
            assert_eq!(line(&after), line(&before) + 1);
        }
    }
}

#[test]
#[ignore = "creates seven independent repositories under ALULA_ADVANCED"]
fn create_advanced_projects() {
    let dir = PathBuf::from(std::env::var_os("ALULA_ADVANCED").unwrap());
    fs::create_dir_all(&dir).unwrap();
    let mut readme = String::from(
        "# Alula 分层订单样例\n\n请在 Alula 中分别打开各个子仓库。Java 见 [spring-orders](spring-orders/)。\n\n下列七个项目使用相同的购物篮，商品小计为 400 分，会员价 360 分，使用代金券后为 350 分。可停用 LSP，在入口最后一次调用上按住 ⌘ 点击，再点服务中的第二个符号。搜索两个定义时都能看到 legacy 同名项，跳转应落在表中的路径。用 ⌥⌘← 和 ⌥⌘→ 检查前后位置。\n\n|仓库|入口|第一次跳转|第二次跳转|\n|---|---|---|---|\n",
    );
    for (p, second) in advanced::PROJECTS {
        let root = dir.join(p.language);
        p.write(&root);
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgSign=false",
                    "-c",
                    "user.name=Alula Lab",
                    "-c",
                    "user.email=lab@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            output.stdout
        };
        git(&["add", "."]);
        git(&["commit", "-qm", "Add checkout service and legacy pricing"]);
        assert!(git(&["status", "--porcelain"]).is_empty());
        readme.push_str(&format!(
            "|[{}]({}/)|{}|{} → {} · {}|{} → {}|\n",
            p.language,
            p.language,
            p.files[0].0,
            p.call,
            p.files[1].0,
            p.definition,
            second,
            p.files[2].0
        ));
    }
    readme.push_str("\n在 Go、TypeScript、PHP 和 Rust 中对 Discount 查找实现，应找到 Member 和 Voucher。Go 的旧版 Member 使用浮点参数，不符合接口。Python 使用结构化协议，JavaScript 使用继承，C 使用函数指针。\n");
    use std::io::Write;
    fs::File::create_new(dir.join("README.md"))
        .unwrap()
        .write_all(readme.as_bytes())
        .unwrap();
}

#[test]
fn c_quoted_headers_keep_visible_declarations_and_stay_in_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    for header in ["src/a.h", "b.h", "late.h", "../outside.h"] {
        fs::write(root.join(header), "int score(void);\n").unwrap();
    }
    let text = r#"#include "a.h"
#include "../b.h"
#include "../../outside.h"
int run(void) { return score(); }
#include "../late.h"
"#;
    let source = SourceId::project(&root, Path::new("src/report.c")).unwrap();
    let result = resolve(
        None,
        Query {
            source: &source,
            text,
            offset: text.find("score").unwrap(),
            intent: Intent::Smart,
            cancel: &AtomicBool::new(false),
        },
    )
    .unwrap();
    assert_eq!(result.targets.len(), 2, "{result:?}");
    for header in ["src/a.h", "b.h"] {
        assert!(
            result
                .targets
                .iter()
                .any(|t| t.source.git_path() == Some(Path::new(header)))
        );
    }
}
