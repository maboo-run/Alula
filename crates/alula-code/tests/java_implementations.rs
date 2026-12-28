//! A large implementation list must not force a batch of decompilations.
#![cfg(unix)]

use alula_code::navigation::*;
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool, time::Duration};

const APP: &str =
    "package app;\nclass Usage {\n Map<String, Long> map;\n List<Long> many;\n Single one;\n}";
const LOCAL: &str = "package app;\nclass Local implements Map {}";

struct Fixture {
    client: lsp::Client,
    source: SourceId,
    tmp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("project");
        let script = tmp.path().join("server.py");
        fs::write(&script, include_str!("fixtures/java_implementations.py")).unwrap();
        fs::write(tmp.path().join("fetches"), "").unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .arg(&repo)
                .status()
                .unwrap()
                .success()
        );
        fs::write(repo.join("Usage.java"), APP).unwrap();
        fs::write(repo.join("Local.java"), LOCAL).unwrap();
        let source = SourceId::project(&repo, Path::new("Usage.java")).unwrap();
        let command = shell_words::join(["python3", script.to_str().unwrap()]);
        let client = lsp::Client::new([("java".into(), command)].into(), 4)
            .with_deferred_java_implementations();
        Self {
            client,
            source,
            tmp,
        }
    }

    fn status(&self) -> Vec<u8> {
        let out = Command::new("git")
            .current_dir(self.source.project_root())
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    }

    fn fetches(&self) -> String {
        fs::read_to_string(self.tmp.path().join("fetches")).unwrap()
    }

    fn query(&self, name: &str) -> Resolution {
        let r = resolve_with_server(
            None,
            Query {
                source: &self.source,
                text: APP,
                offset: APP.find(name).unwrap() + 1,
                intent: Intent::Implementations,
                cancel: &AtomicBool::new(false),
            },
            &[],
            Default::default(),
            Some(&self.client),
        )
        .unwrap();
        assert_eq!(r.server.as_ref().unwrap().phase, lsp::Phase::Matched);
        assert_eq!(r.intent, Intent::Implementations);
        assert!(!r.truncated);
        r
    }

    fn select(&self, r: &Resolution, name: &str) -> Target {
        let candidate = r.deferred.iter().find(|c| c.name() == name).unwrap();
        assert_eq!(candidate.path().extension().unwrap(), "java");
        assert!(candidate.display().contains("lib.jar"));
        assert!(!candidate.display().contains('?'));
        let result = self
            .client
            .resolve_java_candidate(candidate, &AtomicBool::new(false))
            .unwrap();
        self.check_target(&result, name.rsplit('$').next().unwrap())
    }

    fn check_target(&self, r: &Resolution, name: &str) -> Target {
        assert_eq!(r.candidate_count(), 1);
        assert!(r.verified_jump());
        let t = &r.targets[0];
        assert_eq!(t.evidence, Evidence::LanguageServer);
        assert_eq!(t.source.project_root(), self.source.project_root());
        assert!(t.source.git_path().is_none());
        let text = t.source.read(1024).unwrap();
        assert!(t.verify(&text));
        assert_eq!(t.position.offset(&text), text.rfind(name));
        t.clone()
    }
}

#[test]
fn mixed_candidates_distinguish_binary_classes_in_the_same_source() {
    let f = Fixture::new();
    let status = f.status();
    let r = f.query("Map");
    assert_eq!(r.candidate_count(), 4);
    assert_eq!(r.deferred.len(), 3);
    let local = &r.targets[0];
    assert_eq!(local.source.git_path(), Some(Path::new("Local.java")));
    assert!(local.verify(LOCAL));
    assert_eq!(local.position.offset(LOCAL), LOCAL.find("Local"));
    assert_eq!(f.fetches(), "");
    let right = f.select(&r, "Buckets$Right");
    assert_eq!(right, f.select(&r, "Buckets$Right"));
    assert_eq!(f.fetches(), "Buckets$Right\n");
    let left = f.select(&r, "Buckets$Left");
    assert!(!left.source.same_virtual_snapshot(&right.source));
    assert_eq!(f.fetches(), "Buckets$Right\nBuckets$Left\n");
    assert_eq!(f.status(), status);
}

#[test]
fn candidates_beyond_the_fetch_budget_remain_available_without_decompiling_others() {
    let f = Fixture::new();
    let r = f.query("List");
    assert_eq!(r.candidate_count(), 32);
    assert!(r.targets.is_empty());
    assert_eq!(f.fetches(), "");
    let last = f.select(&r, "Impl31");
    assert_eq!(last.source.path(), Path::new("Impl31.java"));
    assert_eq!(f.fetches(), "Impl31\n");
}

#[test]
fn cancelled_or_expired_candidates_do_not_fetch_from_another_session() {
    let f = Fixture::new();
    let old = f.query("List");
    let c = &old.deferred[0];
    assert!(
        f.client
            .resolve_java_candidate(c, &AtomicBool::new(true))
            .is_err()
    );
    assert!(f.client.release_idle(Duration::ZERO));
    let current = f.query("List");
    assert!(
        f.client
            .resolve_java_candidate(c, &AtomicBool::new(false))
            .is_err()
    );
    assert_eq!(f.fetches(), "");
    f.select(&current, "Impl0");
}

#[test]
fn one_implementation_still_opens_directly_at_its_declaration() {
    let f = Fixture::new();
    let r = f.query("Single");
    assert!(r.deferred.is_empty());
    f.check_target(&r, "Only");
    assert_eq!(f.fetches(), "Only\n");
}
