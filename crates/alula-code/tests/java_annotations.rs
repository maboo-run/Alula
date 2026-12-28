use alula_code::{navigation::*, *};
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

#[test]
fn annotation_names_respect_imports_packages_and_declaration_kind() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };
    git(&["init", "-q"]);
    for (file, text) in [
        ("Local.java", "package ui; @interface Guard {}"),
        (
            "Audit.java",
            "package audit; public @interface Guard { int value() default 0; }",
        ),
        ("Other.java", "package other; public @interface Guard {}"),
        ("Fake.java", "package fake; public class Guard {}"),
        ("Usage.java", "package client; class Usage {}"),
    ] {
        fs::write(root.join(file), text).unwrap();
    }
    let status = git(&["status", "--porcelain"]);
    let source = SourceId::project(root, Path::new("Usage.java")).unwrap();
    let files = list_files(root, 50).unwrap();
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/symbols.sqlite")).unwrap();
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    // The current buffer may contain a package or a declaration not on disk.
    for (marked, expected) in [
        (
            "package ui; import audit.*; @|Guard class Usage {}",
            Some("Local.java"),
        ),
        (
            "package ui; import audit.Guard; @|Guard(3) class Usage {}",
            Some("Audit.java"),
        ),
        (
            "package client; import audit.*; class Usage { @|Guard int count; }",
            Some("Audit.java"),
        ),
        (
            "package ui; import other.Guard; @audit.|Guard(1) class Usage {}",
            Some("Audit.java"),
        ),
        (
            "package client; @Wrapper(value = @other.|Guard) class Usage {}",
            Some("Other.java"),
        ),
        (
            "package client; @interface Guard {} @|Guard class Usage {}",
            Some("Usage.java"),
        ),
        (
            "package client; import missing.Guard; @|Guard class Usage {}",
            None,
        ),
        (
            "package client; import fake.Guard; @|Guard class Usage {}",
            None,
        ),
        ("package fake; import audit.*; @|Guard class Usage {}", None),
        (
            "package client; import static audit.*; @|Guard class Usage {}",
            None,
        ),
        ("package client; @|Guard class Usage {}", None),
    ] {
        let offset = marked.find('|').unwrap();
        let text = marked.replace('|', "");
        for db in [None, Some(&index)] {
            for intent in [Intent::Smart, Intent::Declaration, Intent::Implementations] {
                let result = resolve_with_files(
                    db,
                    Query {
                        source: &source,
                        text: &text,
                        offset,
                        intent,
                        cancel: &cancel,
                    },
                    &files,
                )
                .unwrap();
                assert_eq!(result.intent, Intent::Declaration, "{marked} {result:?}");
                let Some(file) = expected else {
                    assert!(result.targets.is_empty(), "{marked} {result:?}");
                    continue;
                };
                assert!(result.verified_jump(), "{marked} {result:?}");
                assert_eq!(result.targets.len(), 1, "{marked} {result:?}");
                let target = &result.targets[0];
                assert_eq!(target.source.git_path(), Some(Path::new(file)), "{marked}");
                let body = if file == "Usage.java" {
                    text.clone()
                } else {
                    fs::read_to_string(root.join(file)).unwrap()
                };
                assert!(target.verify(&body));
                assert_eq!(target.position.offset(&body), body.find("Guard"));
            }
        }
    }
    assert_eq!(git(&["status", "--porcelain"]), status);
}

#[cfg(unix)]
#[test]
fn sdk_annotation_must_be_an_annotation_declaration() {
    use std::os::unix::fs::PermissionsExt;
    let repo = tempfile::tempdir().unwrap();
    let sdk = tempfile::tempdir().unwrap();
    let base = sdk.path().canonicalize().unwrap();
    fs::create_dir(base.join("bin")).unwrap();
    let tool = base.join("bin/javac");
    fs::write(&tool, "").unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let dir = base.join("src/java.base/java/lang");
    fs::create_dir_all(&dir).unwrap();
    let body = "package java.lang; public @interface Override {}";
    fs::write(dir.join("Override.java"), body).unwrap();
    fs::write(
        dir.join("String.java"),
        "package java.lang; public class String {}",
    )
    .unwrap();
    let source = SourceId::project(repo.path(), Path::new("Client.java")).unwrap();
    let text = "class Client { @Override @String void run() {} }";
    let query = |name: &str| {
        resolve_with_tools(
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
            &[("java".into(), base.clone())].into(),
            None,
        )
        .unwrap()
    };
    let resolved = query("Override");
    assert!(resolved.verified_jump());
    let target = &resolved.targets[0];
    assert_eq!(target.source.git_path(), None);
    assert_eq!(
        target.source.root().join(target.source.path()),
        dir.join("Override.java")
    );
    assert!(target.verify(body));
    assert_eq!(target.position.offset(body), body.find("Override"));
    assert!(query("String").targets.is_empty());
}
