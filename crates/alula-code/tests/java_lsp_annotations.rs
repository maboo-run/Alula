//! Exercise the built-in JDT transport without launching an IDE or touching a Maven cache.
#![cfg(unix)]

use alula_code::navigation::*;
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

const APP: &str = "package app;\nimport lib.*;\n@Traced(\"save\")\n@Audited\nclass Service {}\n\
    @Missing\n@Local class Other {}\nclass Missing {}\n@interface Local {}";

// JDT uses the SourceFile attribute when present and the class file name otherwise.
// Returning the precise URI (including its opaque query) matters for subsequent requests.
const SERVER: &str = include_str!("fixtures/java_annotations.py");

fn fixture() -> (tempfile::TempDir, SourceId, lsp::Client) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("project");
    let server = tmp.path().join("server.py");
    fs::write(&server, SERVER).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    fs::write(repo.join("Service.java"), APP).unwrap();
    let src = SourceId::project(&repo, Path::new("Service.java")).unwrap();
    let command = shell_words::join(["python3", server.to_str().unwrap()]);
    let client = lsp::Client::new([("java".into(), command)].into(), 4);
    (tmp, src, client)
}

fn query(client: &lsp::Client, source: &SourceId, name: &str) -> Resolution {
    let text = source.read(1024).unwrap();
    resolve_with_server(
        None,
        Query {
            source,
            text: &text,
            offset: text.find(&format!("@{name}")).unwrap() + 1,
            intent: Intent::Smart,
            cancel: &AtomicBool::new(false),
        },
        &[],
        Default::default(),
        Some(client),
    )
    .unwrap()
}

fn jump(client: &lsp::Client, source: &SourceId, name: &str) -> Target {
    let result = query(client, source, name);
    assert_eq!(result.targets.len(), 1, "{result:?}");
    let target = &result.targets[0];
    assert_eq!(target.evidence, Evidence::LanguageServer);
    assert_eq!(target.source.project_root(), source.project_root());
    assert!(target.source.git_path().is_none());
    assert_eq!(target.source.path(), Path::new(&format!("{name}.java")));
    let body = target.source.read(1024).unwrap();
    assert!(target.verify(&body));
    assert_eq!(target.position.offset(&body), body.rfind(name), "{body}");
    target.clone()
}

#[test]
fn jdt_annotation_does_not_accept_a_use_or_an_unrelated_class() {
    let (_tmp, src, client) = fixture();
    let missing = query(&client, &src, "Missing");
    assert_eq!(missing.server.as_ref().unwrap().phase, lsp::Phase::Empty);
    assert!(missing.targets.is_empty(), "{missing:?}");
    let valid = query(&client, &src, "Local");
    assert_eq!(valid.targets.len(), 1, "{valid:?}");
    let hit = &valid.targets[0];
    assert_eq!(hit.source, src);
    assert_eq!(hit.evidence, Evidence::LanguageServer);
    assert_eq!(hit.position.offset(APP), APP.rfind("Local"));
}

#[test]
fn jdt_annotation_prefers_the_declaration_over_a_javadoc_mention() {
    let (_tmp, src, client) = fixture();
    jump(&client, &src, "Audited");
}

#[test]
fn jdt_class_uri_keeps_java_navigation_and_cached_snapshot_identity() {
    let (_tmp, src, client) = fixture();
    let git_status = || {
        Command::new("git")
            .current_dir(src.project_root())
            .args(["status", "--porcelain"])
            .output()
            .unwrap()
            .stdout
    };
    let before = git_status();
    let first = jump(&client, &src, "Traced");
    assert!(first.source.display().contains("反编译"));
    assert_eq!(first, jump(&client, &src, "Traced"));
    let chained = jump(&client, &first.source, "Audited");
    assert_eq!(chained, jump(&client, &src, "Audited"));
    assert_eq!(before, git_status());
}
