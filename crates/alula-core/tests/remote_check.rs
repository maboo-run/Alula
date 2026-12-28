#![cfg(unix)]

use alula_core::{CancellationToken, Repository};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn git(path: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(path)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?} {result:?}");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn project() -> (TempDir, TempDir, Repository) {
    let local = tempdir().unwrap();
    let bare = tempdir().unwrap();
    let root = local.path();
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["commit", "--allow-empty", "-m", "base"]);
    git(bare.path(), &["init", "--bare"]);
    git(
        root,
        &["remote", "add", "team", bare.path().to_str().unwrap()],
    );
    git(
        root,
        &["push", "-u", "team", "HEAD:refs/heads/review/topic"],
    );
    let executable = root.join(".git/trace-git");
    fs::write(
        &executable,
        r#"#!/bin/sh
for arg in "$@"; do
    case "$arg" in
        ls-remote|fetch|pull|merge|rebase) echo "$arg" >> .git/network ;;
    esac
done
if test -f .git/change-upstream; then
    for arg in "$@"; do
        if test "$arg" = ls-remote; then
            git "$@" || exit 1
            git config branch.main.merge refs/heads/other
            exit $?
        fi
    done
fi
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let repo = Repository::open_with_git(root, executable).unwrap();
    (local, bare, repo)
}

fn calls(repo: &Repository) -> String {
    fs::read_to_string(repo.root().join(".git/network")).unwrap_or_default()
}

fn advance(bare: &TempDir) -> String {
    let branch = "refs/heads/review/topic";
    let next = git(
        bare.path(),
        &[
            "commit-tree",
            "review/topic^{tree}",
            "-p",
            branch,
            "-m",
            "update",
        ],
    );
    git(bare.path(), &["update-ref", branch, &next]);
    next
}

#[test]
fn only_changed_upstream_is_fetched_even_when_local_commits_exist() {
    let (_local, bare, repo) = project();
    let root = repo.root();
    let base = git(root, &["rev-parse", "HEAD"]);
    git(root, &["commit", "--allow-empty", "-m", "mine"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    fs::write(root.join("draft"), "staged").unwrap();
    git(root, &["add", "draft"]);
    fs::write(root.join("draft"), "working").unwrap();
    fs::write(root.join(".git/FETCH_HEAD"), "manual fetch\n").unwrap();
    let status = git(root, &["status", "--porcelain"]);
    assert!(!repo.fetch_if_upstream_changed().unwrap());
    assert_eq!(calls(&repo), "ls-remote\n");
    let next = advance(&bare);
    git(bare.path(), &["update-ref", "refs/heads/unrelated", &next]);
    assert!(repo.fetch_if_upstream_changed().unwrap());
    assert_eq!(git(root, &["rev-parse", "team/review/topic"]), next);
    assert!(git(root, &["branch", "-r", "--list", "team/unrelated"]).is_empty());
    let counts = repo.snapshot().unwrap().review.tracking.unwrap();
    assert_eq!((counts.behind, counts.ahead), (1, 1));
    assert!(!repo.fetch_if_upstream_changed().unwrap());
    assert_eq!(calls(&repo), "ls-remote\nls-remote\nfetch\nls-remote\n");
    git(
        bare.path(),
        &["update-ref", "refs/heads/review/topic", &base],
    );
    assert!(repo.fetch_if_upstream_changed().unwrap());
    let counts = repo.snapshot().unwrap().review.tracking.unwrap();
    assert_eq!((counts.behind, counts.ahead), (0, 1));
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(root, &["status", "--porcelain"]), status);
    assert_eq!(git(root, &["show", ":draft"]), "staged");
    assert_eq!(fs::read_to_string(root.join("draft")).unwrap(), "working");
    assert_eq!(
        fs::read_to_string(root.join(".git/FETCH_HEAD")).unwrap(),
        "manual fetch\n"
    );
}

#[test]
fn skips_missing_or_local_upstream_detached_head_and_cancelled_checks() {
    let (_local, _bare, repo) = project();
    let root = repo.root();
    let token = CancellationToken::default();
    token.cancel();
    assert!(
        repo.clone()
            .with_cancellation(token)
            .fetch_if_upstream_changed()
            .is_err()
    );
    git(root, &["branch", "--unset-upstream"]);
    assert!(!repo.fetch_if_upstream_changed().unwrap());
    git(root, &["branch", "neighbor"]);
    git(root, &["branch", "--set-upstream-to=neighbor"]);
    assert!(!repo.fetch_if_upstream_changed().unwrap());
    git(root, &["switch", "--detach"]);
    assert!(!repo.fetch_if_upstream_changed().unwrap());
    assert!(calls(&repo).is_empty());
}

#[test]
fn failed_probe_and_retargeted_branch_never_trigger_fetch() {
    let (_local, bare, repo) = project();
    let root = repo.root();
    let before = git(root, &["rev-parse", "team/review/topic"]);
    advance(&bare);
    git(root, &["remote", "set-url", "team", "./nonexistent.git"]);
    assert!(repo.fetch_if_upstream_changed().is_err());
    git(
        root,
        &["remote", "set-url", "team", bare.path().to_str().unwrap()],
    );
    fs::write(root.join(".git/change-upstream"), "").unwrap();
    assert!(!repo.fetch_if_upstream_changed().unwrap());
    assert_eq!(calls(&repo), "ls-remote\nls-remote\n");
    assert_eq!(git(root, &["rev-parse", "team/review/topic"]), before);
}

#[test]
fn missing_tracking_ref_is_recovered_and_deleted_remote_is_not_pruned() {
    let (_local, bare, repo) = project();
    let root = repo.root();
    git(
        root,
        &["update-ref", "-d", "refs/remotes/team/review/topic"],
    );
    assert!(repo.fetch_if_upstream_changed().unwrap());
    let before = git(root, &["rev-parse", "team/review/topic"]);
    git(
        bare.path(),
        &["update-ref", "-d", "refs/heads/review/topic"],
    );
    assert!(repo.fetch_if_upstream_changed().is_err());
    assert_eq!(calls(&repo), "ls-remote\nfetch\nls-remote\n");
    assert_eq!(git(root, &["rev-parse", "team/review/topic"]), before);
}
