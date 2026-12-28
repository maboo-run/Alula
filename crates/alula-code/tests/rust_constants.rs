use alula_code::constant_ranges;
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn check(root: &Path, path: &str, marked: &str) {
    let mut text = String::new();
    let mut expected = Vec::new();
    for (i, s) in marked.split('§').enumerate() {
        if i % 2 == 1 {
            expected.push(text.len()..text.len() + s.len());
        }
        text.push_str(s);
    }
    let ranges = constant_ranges(
        Some(&alula_code::HighlightProject::new(root)),
        Path::new(path),
        &text,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(ranges, expected, "{text}");
}

#[test]
fn rust_use_paths_verify_exports_and_respect_shadowing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("src/ui/panel/quota")).unwrap();
    fs::write(root.join("src/shared.rs"), "pub const Retry: u8 = 2; pub(crate) const TTL: u8 = 3; const Hidden: u8 = 4; pub fn Call() {}").unwrap();
    fs::write(
        root.join("src/ui/flags.rs"),
        "pub const ENABLED: bool = true;",
    )
    .unwrap();
    fs::write(
        root.join("src/ui/panel/quota/mod.rs"),
        "pub const CAP: u8 = 9;",
    )
    .unwrap();
    fs::write(root.join("src/other.rs"), "pub const NotShared: u8 = 4;").unwrap();
    check(
        root,
        "src/ui/panel.rs",
        r#"
mod quota;
use crate::shared::{§Retry§ as §Limit§, §TTL§, NotShared, Hidden, Call};
use crate::shared as cfg;
use super::flags::§ENABLED§;
use self::quota::§CAP§;
fn read() {
    let _ = (§Limit§, §TTL§, §ENABLED§, §CAP§, quota::§CAP§, cfg::§Retry§);
    let _ = (Hidden, NotShared, Retry, unknown::TTL, cfg::Hidden);
    Call();
}
fn other(Limit: u8) { let _ = (Limit, §TTL§); }
"#,
    );
}

#[test]
fn rust_mod_uses_only_top_level_constants_and_ignores_inline_namesakes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/policy.rs"),
        "pub const LIMIT: u8 = 1; impl A { pub const OTHER: u8 = 5; }",
    )
    .unwrap();
    fs::write(root.join("src/inline.rs"), "pub const LIMIT: u8 = 3;").unwrap();
    check(
        root,
        "src/lib.rs",
        r#"
mod policy;
mod inline {}
fn read() { let _ = (policy::§LIMIT§, policy::OTHER, inline::LIMIT, LIMIT); }
"#,
    );
}

#[test]
fn parent_constants_and_nested_aliases_share_navigation_paths() {
    use alula_code::navigation::{Intent, Query, SourceId, resolve};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("src/core")).unwrap();
    let body = "pub const Rate: u8 = 3; pub fn refresh() {}";
    fs::write(root.join("src/core/limits.rs"), body).unwrap();
    fs::write(root.join("src/lib.rs"), "const LOCAL: u8 = 1;").unwrap();
    let path = "src/client.rs";
    check(
        root,
        path,
        r#"
use super::§LOCAL§;
use crate::{core::{limits::{§Rate§ as §Fallback§}}};
fn run() { let _ = (§LOCAL§, §Fallback§); }
"#,
    );
    let text = "use crate::{core::{limits::{refresh as update}}}; fn run() { update(); }";
    let source = SourceId::project(root, Path::new(path)).unwrap();
    let result = resolve(
        None,
        Query {
            source: &source,
            text,
            offset: text.rfind("update").unwrap(),
            intent: Intent::Declaration,
            cancel: &AtomicBool::new(false),
        },
    )
    .unwrap();
    assert_eq!(result.targets.len(), 1, "{result:?}");
    let target = &result.targets[0];
    assert_eq!(target.source.path(), Path::new("src/core/limits.rs"));
    assert_eq!(target.position.offset(body), body.find("refresh"));
    assert!(target.verify(body));
}
