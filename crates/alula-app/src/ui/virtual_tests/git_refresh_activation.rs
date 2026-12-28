use super::compare::{git, repository};
use super::*;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};

fn tracked_project() -> (tempfile::TempDir, tempfile::TempDir) {
    let local = repository();
    let root = local.path();
    let bare = tempfile::tempdir().unwrap();
    let remote = bare.path().to_str().unwrap();
    git(root, &["clone", "--local", "--bare", "-q", ".", remote]);
    git(root, &["remote", "add", "team", remote]);
    git(root, &["fetch", "team"]);
    git(root, &["branch", "--set-upstream-to=team/main", "main"]);
    // Both branches start at the same commit but use different upstreams.
    git(root, &["branch", "review"]);
    git(root, &["branch", "--set-upstream-to=team/base", "review"]);
    let trace = root.join(".git/trace-remote");
    fs::write(
        &trace,
        r#"#!/bin/sh
for arg in "$@"; do
    case "$arg" in
        ls-remote|fetch|pull|merge|rebase) echo "$arg" >> .git/remote-events ;;
    esac
done
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(trace, fs::Permissions::from_mode(0o755)).unwrap();
    (local, bare)
}

fn advance(remote: &Path, name: &str) {
    let next = git(
        remote,
        &[
            "-c",
            "user.name=Team",
            "-c",
            "user.email=team@example.invalid",
            "commit-tree",
            "main^{tree}",
            "-p",
            "main",
            "-m",
            "new remote commit",
        ],
    );
    git(
        remote,
        &[
            "update-ref",
            &format!("refs/heads/{name}"),
            std::str::from_utf8(&next).unwrap().trim(),
        ],
    );
}

fn events(root: &Path) -> String {
    fs::read_to_string(root.join(".git/remote-events")).unwrap_or_default()
}

fn settled(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    root: &Path,
    branch: &str,
) {
    poll_until(view, win, |s| {
        s.root.as_deref() == Some(root)
            && s.snapshot.as_ref().is_some_and(|v| v.branch == branch)
            && !s.busy
            && s.automatic_refresh.is_none()
            && s.remote_check.is_none()
    });
}

fn open(
    view: &gpui::Entity<Workspace>,
    win: &mut gpui::VisualTestContext,
    root: &Path,
    minutes: u32,
) {
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.git_executable = Some(root.join(".git/trace-remote"));
            s.settings.refresh_seconds = 0;
            s.settings.periodic_fetch_minutes = minutes;
            s.request_open(root.to_owned(), w, cx);
        })
    });
    settled(view, win, root, "main");
}

#[gpui::test]
fn checks_cold_open_and_cached_reactivation_once_each(cx: &mut TestAppContext) {
    let (local, bare) = tracked_project();
    let root = local.path().canonicalize().unwrap();
    let before = git(&root, &["rev-parse", "HEAD"]);
    let status = git(&root, &["status", "--porcelain"]);
    advance(bare.path(), "main");
    let (view, win) = workspace(cx);
    open(&view, win, &root, 1440);
    assert_eq!(events(&root), "ls-remote\nfetch\n");
    assert!(win.debug_bounds("branch-behind-1").is_some());
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), before);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    click(win, "refresh");
    settled(&view, win, &root, "main");
    assert_eq!(events(&root), "ls-remote\nfetch\n");

    let other = repository();
    let second = other.path().canonicalize().unwrap();
    win.update(|w, cx| view.update(cx, |s, cx| s.request_open(second.clone(), w, cx)));
    settled(&view, win, &second, "main");
    assert!(events(&second).is_empty());
    click(win, "project-label-0");
    settled(&view, win, &root, "main");
    assert_eq!(events(&root), "ls-remote\nfetch\nls-remote\n");
}

#[gpui::test]
fn only_a_confirmed_switch_checks_the_new_upstream_even_at_the_same_commit(
    cx: &mut TestAppContext,
) {
    let (local, bare) = tracked_project();
    let root = local.path().canonicalize().unwrap();
    let head = git(&root, &["rev-parse", "HEAD"]);
    let status = git(&root, &["status", "--porcelain"]);
    advance(bare.path(), "base");
    let (view, win) = workspace(cx);
    open(&view, win, &root, 1440);
    let initial = events(&root);
    for answer in ["取消", "切换"] {
        click(win, "branch-picker");
        win.simulate_keystrokes("cmd-a");
        win.simulate_input("review");
        win.run_until_parked();
        win.simulate_keystrokes("enter");
        let deadline = Instant::now() + Duration::from_secs(8);
        while !has_dialog(win) {
            win.update(|w, cx| view.update(cx, |s, cx| s.poll(w, cx)));
            win.run_until_parked();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(6));
        }
        answer_dialog(win, answer);
        if answer == "取消" {
            win.simulate_keystrokes("escape");
            settled(&view, win, &root, "main");
            assert_eq!(events(&root), initial);
        }
    }
    settled(&view, win, &root, "review");
    assert_eq!(events(&root), format!("{initial}ls-remote\nfetch\n"));
    assert!(win.debug_bounds("branch-behind-1").is_some());
    assert_eq!(
        git(&root, &["rev-parse", "team/base"]),
        git(bare.path(), &["rev-parse", "base"])
    );
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    git(&root, &["switch", "-q", "main"]);
    click(win, "refresh");
    settled(&view, win, &root, "main");
    assert_eq!(
        events(&root),
        format!("{initial}ls-remote\nfetch\nls-remote\n")
    );
    git(&root, &["commit", "--allow-empty", "-m", "local"]);
    click(win, "refresh");
    settled(&view, win, &root, "main");
    assert_eq!(
        events(&root),
        format!("{initial}ls-remote\nfetch\nls-remote\n")
    );
}

#[gpui::test]
fn disabled_remote_checks_stay_off_on_open_and_switch(cx: &mut TestAppContext) {
    let (local, bare) = tracked_project();
    let root = local.path().canonicalize().unwrap();
    advance(bare.path(), "main");
    let (view, win) = workspace(cx);
    open(&view, win, &root, 0);
    git(&root, &["switch", "-q", "review"]);
    click(win, "refresh");
    settled(&view, win, &root, "review");
    assert!(events(&root).is_empty());
}
