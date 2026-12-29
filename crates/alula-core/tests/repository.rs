use alula_core::{CancellationToken, DiffTarget, Repository};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fixture() -> (TempDir, Repository) {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-b", "main"]);
    git(
        dir.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Alula Test"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    git(dir.path(), &["config", "core.hooksPath", ".git/hooks"]);
    let repo = Repository::open(dir.path()).unwrap();
    (dir, repo)
}

#[test]
fn literal_paths_and_unborn_index() {
    let (_dir, repo) = fixture();
    let scope = repo.history_scope(Some("HEAD")).unwrap();
    assert!(repo.history_page(&scope, 0, 10, "").unwrap().is_empty());
    assert!(repo.history_scope(Some("refs/heads/missing")).is_err());
    let path = Path::new("中文 [1].txt");
    fs::write(repo.root().join(path), b"first\n").unwrap();
    assert_eq!(repo.snapshot().unwrap().changes[0].path, path);
    let working = repo.diff(&DiffTarget::Working, path).unwrap();
    assert_eq!(working.new.as_deref(), Some(b"first\n".as_slice()));
    assert!(working.patch.windows(6).any(|s| s == b"+first"));
    let [old, new] = repo.diff_blame(&DiffTarget::Working, path, [b"", b"first\n"]);
    assert!(old.unwrap().is_empty());
    assert!(new.unwrap()[0].uncommitted);
    repo.stage(path).unwrap();
    assert_eq!(repo.diff(&DiffTarget::Staged, path).unwrap().old, None);
    repo.unstage(path).unwrap();
    assert_eq!(repo.snapshot().unwrap().changes[0].index, '?');
    assert!(repo.read_file(Path::new("../file")).is_err());
}

#[test]
fn hunk_staging_and_history() {
    let (_dir, repo) = fixture();
    let path = Path::new("file");
    let base = (0..30).map(|line| format!("{line}\n")).collect::<String>();
    fs::write(repo.root().join(path), &base).unwrap();
    repo.stage(path).unwrap();
    repo.commit("base").unwrap();
    let changed = base.replacen("0\n", "first\n", 1).replace("29\n", "last\n");
    fs::write(repo.root().join(path), changed).unwrap();
    repo.stage_hunk(path, 1).unwrap();
    let indexed = repo.diff(&DiffTarget::Staged, path).unwrap().new.unwrap();
    assert!(indexed.starts_with(b"0\n"));
    assert!(indexed.ends_with(b"last\n"));
    repo.unstage_hunk(path, 0).unwrap();
    assert_eq!(
        repo.diff(&DiffTarget::Staged, path).unwrap().old,
        Some(base.into_bytes())
    );
    assert_eq!(repo.history(0, 10).unwrap()[0].subject, "base");
    assert_eq!(repo.blame(path, Some("HEAD")).unwrap().len(), 30);
}

#[test]
fn stash_preview_reads_saved_untracked_content() {
    let (_dir, repo) = fixture();
    let tracked = Path::new("tracked");
    fs::write(repo.root().join(tracked), b"base\n").unwrap();
    repo.stage(tracked).unwrap();
    repo.commit("base").unwrap();
    let path = Path::new("untracked");
    fs::write(repo.root().join(path), b"saved\n").unwrap();
    repo.stash_save("saved").unwrap();
    assert!(!repo.root().join(path).exists());
    fs::write(repo.root().join(path), b"current\n").unwrap();
    let stash = &repo.snapshot().unwrap().stashes[0].id;
    let preview = repo.stash_preview(stash, path).unwrap();
    assert_eq!(preview.old, None);
    assert_eq!(preview.new.unwrap(), b"saved\n");
    assert!(repo.stash_files(stash).unwrap().contains(&path.to_owned()));
    assert_eq!(repo.read_file(path).unwrap(), b"current\n");
}

#[test]
fn cancelled_repository_operation_exits() {
    let (_dir, repo) = fixture();
    let token = CancellationToken::default();
    token.cancel();
    assert!(repo.with_cancellation(token).snapshot().is_err());
}

#[test]
fn switch_tracks_exact_remote_and_resolves_annotated_tag() {
    let (dir, repo) = fixture();
    let file = Path::new("file");
    fs::write(dir.path().join(file), b"base\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("base").unwrap();
    git(dir.path(), &["tag", "-a", "release", "-m", "release"]);
    git(dir.path(), &["remote", "add", "origin", "."]);
    git(dir.path(), &["remote", "add", "backup", "."]);
    git(
        dir.path(),
        &["update-ref", "refs/remotes/backup/nested/branch", "HEAD"],
    );
    fs::write(dir.path().join(file), b"feature\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("feature").unwrap();
    git(
        dir.path(),
        &["update-ref", "refs/remotes/origin/nested/branch", "HEAD"],
    );
    repo.branch_create("release").unwrap();
    repo.branch_switch("refs/remotes/origin/nested/branch")
        .unwrap();
    assert_eq!(repo.snapshot().unwrap().branch, "nested/branch");
    repo.branch_switch("main").unwrap();
    assert!(
        repo.branch_switch("refs/remotes/backup/nested/branch")
            .is_err()
    );
    git(dir.path(), &["branch", "-m", "nested/branch", "renamed"]);
    repo.branch_switch("refs/remotes/origin/nested/branch")
        .unwrap();
    assert_eq!(repo.snapshot().unwrap().branch, "renamed");
    repo.branch_switch("refs/tags/release").unwrap();
    assert_eq!(repo.read_file(file).unwrap(), b"base\n");
    assert_eq!(repo.compare("refs/tags/release", "main").unwrap().ahead, 1);
    assert_eq!(
        repo.changed_files(&DiffTarget::Commit("HEAD".to_owned()))
            .unwrap(),
        vec![file.to_owned()]
    );
}

#[cfg(unix)]
#[test]
fn symlink_content_does_not_read_external_targets() {
    use std::os::unix::fs::symlink;
    let (dir, repo) = fixture();
    let external = tempdir().unwrap();
    fs::write(external.path().join("data"), b"secret").unwrap();
    symlink(external.path(), dir.path().join("folder")).unwrap();
    assert!(repo.read_file(Path::new("folder/data")).is_err());
    assert!(repo.stage(Path::new("folder/data")).is_err());
    assert_eq!(
        repo.read_file(Path::new("folder")).unwrap(),
        external.path().as_os_str().as_encoded_bytes()
    );
}

#[cfg(unix)]
#[test]
fn timeout_kills_hook_and_child_process() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let (dir, repo) = fixture();
    let hook = dir.path().join(".git/hooks/pre-commit");
    fs::write(&hook, b"#!/bin/sh\n(sleep 1; touch escaped-hook) &\nwait\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.path().join("file"), "text").unwrap();
    repo.stage(Path::new("file")).unwrap();
    let failure = repo
        .clone()
        .with_timeout(Duration::from_millis(300))
        .commit("blocked")
        .unwrap_err();
    assert!(failure.to_string().contains("timed out"));
    std::thread::sleep(Duration::from_secs(1));
    assert!(!dir.path().join("escaped-hook").exists());
    assert!(repo.history(0, 1).unwrap().is_empty());
}

#[test]
fn safe_push_rejects_force_refspec_from_config() {
    let (dir, repo) = fixture();
    let remote = tempdir().unwrap();
    git(remote.path(), &["init", "--bare", "-b", "main"]);
    let file = Path::new("file");
    fs::write(dir.path().join(file), b"base\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("base").unwrap();
    git(
        dir.path(),
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git(dir.path(), &["push", "-u", "origin", "main"]);
    fs::write(dir.path().join(file), b"published\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("published").unwrap();
    repo.push().unwrap();
    git(dir.path(), &["reset", "--hard", "HEAD^"]);
    fs::write(dir.path().join(file), b"diverged\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("diverged").unwrap();
    git(
        dir.path(),
        &[
            "config",
            "remote.origin.push",
            "+refs/heads/main:refs/heads/main",
        ],
    );
    assert!(repo.push().is_err());
}

#[test]
fn stash_identity_survives_new_stashes_and_restores_index() {
    let (_dir, repo) = fixture();
    let path = Path::new("file");
    let file = repo.root().join(path);
    fs::write(&file, b"base\n").unwrap();
    repo.stage(path).unwrap();
    repo.commit("base").unwrap();
    fs::write(&file, b"indexed\n").unwrap();
    repo.stage(path).unwrap();
    fs::write(&file, b"worktree\n").unwrap();
    repo.stash_save("first").unwrap();
    let first = repo.stashes().unwrap()[0].id.clone();
    fs::write(&file, b"unrelated\n").unwrap();
    repo.stash_save("second").unwrap();
    repo.stash_pop(&first).unwrap();
    assert_eq!(repo.read_file(path).unwrap(), b"worktree\n");
    assert_eq!(
        repo.diff(&DiffTarget::Staged, path).unwrap().new.unwrap(),
        b"indexed\n"
    );
    assert_eq!(repo.stashes().unwrap().len(), 1);
    assert!(repo.stashes().unwrap()[0].message.contains("second"));
}

#[test]
fn pull_stays_fast_forward_only_with_rebase_configured() {
    let (dir, repo) = fixture();
    let remote = tempdir().unwrap();
    git(remote.path(), &["init", "--bare", "-b", "main"]);
    let file = Path::new("file");
    fs::write(dir.path().join(file), b"base\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("base").unwrap();
    git(
        dir.path(),
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git(dir.path(), &["push", "-u", "origin", "main"]);
    let peer = tempdir().unwrap();
    git(
        peer.path(),
        &["clone", remote.path().to_str().unwrap(), "."],
    );
    git(
        peer.path(),
        &["config", "user.email", "peer@example.invalid"],
    );
    git(peer.path(), &["config", "user.name", "Peer"]);
    git(peer.path(), &["config", "core.hooksPath", ".git/hooks"]);
    fs::write(peer.path().join("peer"), b"peer\n").unwrap();
    git(peer.path(), &["add", "peer"]);
    git(peer.path(), &["commit", "-m", "peer"]);
    git(peer.path(), &["push"]);
    repo.fetch().unwrap();
    repo.pull().unwrap();
    assert_eq!(repo.history(0, 1).unwrap()[0].subject, "peer");

    fs::write(peer.path().join("peer"), b"updated\n").unwrap();
    git(peer.path(), &["commit", "-am", "peer updated"]);
    git(peer.path(), &["push"]);
    fs::write(dir.path().join(file), b"local\n").unwrap();
    repo.stage(file).unwrap();
    repo.commit("local").unwrap();
    git(dir.path(), &["config", "pull.rebase", "true"]);
    assert!(repo.pull().is_err());
    assert_eq!(repo.history(0, 1).unwrap()[0].subject, "local");
}

#[test]
fn displayed_hunk_is_rejected_after_patch_changes() {
    let (_dir, repo) = fixture();
    let path = Path::new("file");
    let file = repo.root().join(path);
    fs::write(&file, b"base\n").unwrap();
    repo.stage(path).unwrap();
    repo.commit("base").unwrap();
    fs::write(&file, b"displayed\n").unwrap();
    let diff = repo.diff(&DiffTarget::Working, path).unwrap();
    fs::write(&file, b"changed elsewhere\n").unwrap();
    assert!(repo.stage_hunk_checked(path, 0, &diff.patch).is_err());
    assert!(
        repo.diff(&DiffTarget::Staged, path)
            .unwrap()
            .patch
            .is_empty()
    );
    let current = repo.diff(&DiffTarget::Working, path).unwrap();
    repo.stage_hunk_checked(path, 0, &current.patch).unwrap();
    assert!(repo.unstage_hunk_checked(path, 0, &diff.patch).is_err());
}

#[cfg(unix)]
#[test]
fn worktree_reader_rejects_fifo_without_waiting_for_writer() {
    let (dir, repo) = fixture();
    assert!(
        Command::new("mkfifo")
            .arg(dir.path().join("pipe"))
            .status()
            .unwrap()
            .success()
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(repo.read_file(Path::new("pipe")));
    });
    assert!(
        receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap()
            .is_err()
    );
}

#[test]
fn staged_rename_lists_both_sides_of_non_rename_diff() {
    let (dir, repo) = fixture();
    fs::write(dir.path().join("old"), b"base\n").unwrap();
    repo.stage(Path::new("old")).unwrap();
    repo.commit("base").unwrap();
    git(dir.path(), &["mv", "old", "new"]);
    assert_eq!(
        repo.changed_files(&DiffTarget::Staged).unwrap(),
        vec![Path::new("new"), Path::new("old")]
    );
    assert_eq!(
        repo.diff(&DiffTarget::Staged, Path::new("old"))
            .unwrap()
            .new,
        None
    );
    assert_eq!(
        repo.diff(&DiffTarget::Staged, Path::new("new"))
            .unwrap()
            .old,
        None
    );
}

#[cfg(unix)]
#[test]
fn detached_pipe_holder_cannot_extend_git_timeout() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    let (dir, repo) = fixture();
    let hook = dir.path().join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        b"#!/bin/sh\nperl -MPOSIX -e 'POSIX::setsid() or die; sleep 2' &\nsleep 5\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.path().join("file"), "text").unwrap();
    repo.stage(Path::new("file")).unwrap();
    let start = Instant::now();
    assert!(
        repo.with_timeout(Duration::from_millis(350))
            .commit("blocked")
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    assert!(
        start.elapsed() < Duration::from_millis(1200),
        "detached helper held pipes for {:?}",
        start.elapsed()
    );
}

#[test]
fn checked_file_commit_keeps_other_staged_paths_and_rejects_stale_content() {
    let (_dir, repo) = fixture();
    let a = Path::new("a[2].txt");
    let b = Path::new("b.txt");
    for p in [a, b] {
        fs::write(repo.root().join(p), "base\n").unwrap();
        repo.stage(p).unwrap();
    }
    repo.commit("base").unwrap();
    for p in [a, b] {
        fs::write(repo.root().join(p), "new\n").unwrap();
    }
    repo.stage(b).unwrap();
    assert!(repo.commit_file(a, b"stale\n", "wrong").is_err());
    assert!(repo.commit_file(b, b"new\n", "staged").is_err());
    repo.commit_file(a, b"new\n", "single").unwrap();
    assert_eq!(repo.read_revision("HEAD", a).unwrap(), b"new\n");
    assert_eq!(repo.read_revision("HEAD", b).unwrap(), b"base\n");
    assert_eq!(
        repo.changed_files(&DiffTarget::Staged).unwrap(),
        [b.to_path_buf()]
    );
    assert!(
        repo.worktrees()
            .unwrap()
            .contains(&repo.root().to_path_buf())
    );
}

#[test]
fn line_blame_uses_the_displayed_snapshot_without_writing_it() {
    let (dir, repo) = fixture();
    let path = Path::new("订单 price.go");
    fs::write(dir.path().join(path), "first\nsecond\n").unwrap();
    repo.stage(path).unwrap();
    repo.commit("add lines").unwrap();
    git(dir.path(), &["mv", "订单 price.go", "new.go"]);
    repo.commit("move lines").unwrap();
    let path = Path::new("new.go");
    let preview = b"local\nfirst\nsecond\n";
    let attribution = repo.blame_line(path, preview, 2).unwrap();
    assert_eq!(attribution.line, 2);
    assert_eq!(attribution.original_line, 1);
    assert_eq!(
        attribution.original_path.as_deref(),
        Some(Path::new("订单 price.go"))
    );
    assert_eq!(attribution.summary, "add lines");
    assert!(repo.blame_line(path, preview, 1).unwrap().uncommitted);
    assert!(repo.blame_line(path, preview, 0).is_err());
    assert!(repo.blame_line(path, preview, 4).is_err());
    // A local insertion splits the same original commit into separate groups.
    let split = b"first\nlocal\nsecond\n";
    let rows = repo.blame_displayed(path, split).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows[1].uncommitted);
    let committed = repo.blame(path, Some("HEAD")).unwrap();
    for (i, source) in [0, 2].into_iter().enumerate() {
        let row = &rows[source];
        let single = repo.blame_line(path, split, source + 1).unwrap();
        assert_eq!(row.line, source + 1);
        assert_eq!(row.original_line, i + 1);
        assert_eq!(row.id, single.id);
        assert_eq!(row.id, committed[i].id);
        assert_eq!(row.author, single.author);
        assert_eq!(row.date, single.date);
        assert_eq!(row.summary, single.summary);
        assert_eq!(row.original_path, attribution.original_path);
        assert_eq!(committed[i].original_path, attribution.original_path);
    }
    assert!(repo.status().unwrap().is_empty());
}

#[test]
fn checked_block_selection_preserves_unselected_work_and_index() {
    use alula_core::{HunkAction::*, patch_ranges};
    let (dir, repo) = fixture();
    let path = Path::new("多处 [改动].rs");
    let file = dir.path().join(path);
    let base = (1..=50)
        .map(|n| format!("row {n:02}\n"))
        .collect::<String>();
    fs::write(&file, &base).unwrap();
    repo.stage(path).unwrap();
    repo.commit("initial").unwrap();
    let selected = base.replace("row 02", "first").replace("row 47", "last");
    let edited = selected.replace("row 22", "middle");
    fs::write(&file, &edited).unwrap();
    let working = repo.diff(&DiffTarget::Working, path).unwrap();
    assert_eq!(patch_ranges(&working.patch).len(), 3);
    for invalid in [&[][..], &[0, 0], &[0, 4]] {
        assert!(
            repo.apply_hunks_checked(path, invalid, Rollback, &working.patch)
                .is_err()
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    }
    repo.apply_hunks_checked(path, &[2, 0], Stage, &working.patch)
        .unwrap();
    let staged = repo.diff(&DiffTarget::Staged, path).unwrap();
    assert_eq!(staged.new.as_deref(), Some(selected.as_bytes()));
    assert!(
        repo.apply_hunks_checked(path, &[0], Rollback, &working.patch)
            .is_err()
    );
    let middle = repo.diff(&DiffTarget::Working, path).unwrap();
    fs::write(&file, edited.replace("middle", "later")).unwrap();
    assert!(
        repo.apply_hunks_checked(path, &[0], Rollback, &middle.patch)
            .is_err()
    );
    assert!(fs::read_to_string(&file).unwrap().contains("later"));
    fs::write(&file, &edited).unwrap();
    repo.apply_hunks_checked(path, &[0], Rollback, &middle.patch)
        .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), selected);
    assert_eq!(
        repo.diff(&DiffTarget::Staged, path).unwrap().patch,
        staged.patch
    );
    repo.apply_hunks_checked(path, &[0, 1], Unstage, &staged.patch)
        .unwrap();
    assert!(
        repo.diff(&DiffTarget::Staged, path)
            .unwrap()
            .patch
            .is_empty()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), selected);
    let extra = Path::new("new.rs");
    fs::write(dir.path().join(extra), b"new\n").unwrap();
    let diff = repo.diff(&DiffTarget::Working, extra).unwrap();
    assert!(
        repo.apply_hunks_checked(extra, &[0], Rollback, &diff.patch)
            .is_err()
    );
    assert!(dir.path().join(extra).is_file());
}

#[test]
fn reviewed_push_pins_history_and_rejects_new_commits_and_changed_destination() {
    let (dir, repo) = fixture();
    let remote = tempdir().unwrap();
    git(remote.path(), &["init", "--bare", "-b", "main"]);
    let file = Path::new("lib.rs");
    let commit = |label: &str| {
        fs::write(dir.path().join(file), label).unwrap();
        repo.stage(file).unwrap();
        repo.commit(label).unwrap();
    };
    commit("base");
    assert!(repo.review_push().is_err());
    git(
        dir.path(),
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git(dir.path(), &["push", "-u", "origin", "main"]);
    commit("first");
    let first = repo.review_push().unwrap();
    commit("second");
    assert!(repo.push_reviewed(&first).is_err());
    assert_eq!(repo.transfer_history(&first, 0, 10).unwrap().len(), 1);
    let latest = repo.review_push().unwrap();
    assert_eq!(latest.comparison.ahead, 2);
    assert_eq!(
        repo.transfer_history(&latest, 1, 1).unwrap()[0].subject,
        "first"
    );
    git(
        dir.path(),
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            dir.path().to_str().unwrap(),
        ],
    );
    assert!(repo.push_reviewed(&latest).is_err());
    git(dir.path(), &["config", "--unset", "remote.origin.pushurl"]);
    repo.push_reviewed(&latest).unwrap();
    let done = repo.review_push().unwrap();
    assert_eq!(done.comparison.ahead, 0);
    assert!(repo.push_reviewed(&done).is_err());
}

#[test]
fn pull_review_detects_collisions_stale_heads_and_fast_forwards_only_the_reviewed_range() {
    let (dir, repo) = fixture();
    let remote = tempdir().unwrap();
    git(remote.path(), &["init", "--bare", "-b", "main"]);
    let path = Path::new("model.go");
    fs::write(dir.path().join(path), "base\n").unwrap();
    repo.stage(path).unwrap();
    repo.commit("base").unwrap();
    git(
        dir.path(),
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git(dir.path(), &["push", "-u", "origin", "main"]);
    let peer = tempdir().unwrap();
    git(
        peer.path(),
        &["clone", remote.path().to_str().unwrap(), "."],
    );
    git(
        peer.path(),
        &["config", "user.email", "peer@example.invalid"],
    );
    git(peer.path(), &["config", "user.name", "Peer"]);
    git(peer.path(), &["config", "core.hooksPath", ".git/hooks"]);
    let update = |label: &str| {
        fs::write(peer.path().join(path), label).unwrap();
        git(peer.path(), &["commit", "-am", label]);
        git(peer.path(), &["push"]);
        repo.fetch().unwrap();
    };
    update("first");
    let first = repo.review_pull().unwrap();
    assert!(first.can_apply());
    assert_eq!(
        repo.changed_files(&first.target()).unwrap(),
        [path.to_owned()]
    );
    fs::write(dir.path().join(path), "local").unwrap();
    let conflict = repo.review_pull().unwrap();
    assert_eq!(conflict.overlaps, [path.to_owned()]);
    assert!(!conflict.can_apply());
    assert!(repo.pull_reviewed(&conflict).is_err());
    assert!(repo.pull_reviewed(&first).is_err());
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), "local");
    fs::write(dir.path().join(path), "base\n").unwrap();
    update("second");
    assert!(repo.pull_reviewed(&first).is_err());
    let current = repo.review_pull().unwrap();
    assert_eq!(repo.transfer_history(&current, 0, 200).unwrap().len(), 2);
    repo.pull_reviewed(&current).unwrap();
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), "second");
    assert!(!repo.review_pull().unwrap().can_apply());
}
#[test]
fn changes_match_the_editable_git_scope() {
    let mut change = alula_core::Change {
        path: "hello".into(),
        original_path: None,
        index: 'M',
        worktree: 'M',
    };
    assert!(change.in_scope(false) && change.in_scope(true));
    change.index = 'U';
    change.worktree = 'U';
    assert!(change.in_scope(false) && !change.in_scope(true));
    change.index = '?';
    change.worktree = '?';
    assert!(change.in_scope(false) && !change.in_scope(true));
    change.index = 'A';
    change.worktree = ' ';
    assert!(change.in_scope(true) && !change.in_scope(false));
}

#[test]
fn file_authors_use_last_path_change_and_uncommitted_sides() {
    let (dir, repo) = fixture();
    let p = Path::new("literal [1].go");
    fs::write(dir.path().join(p), "before\n").unwrap();
    repo.stage(p).unwrap();
    repo.commit("base").unwrap();
    git(dir.path(), &["config", "user.name", "Other"]);
    fs::write(dir.path().join("noise"), "noise\n").unwrap();
    repo.stage(Path::new("noise")).unwrap();
    repo.commit("unrelated").unwrap();
    fs::write(dir.path().join(p), "after\n").unwrap();
    assert_eq!(
        repo.file_authors(&DiffTarget::Working, p).unwrap(),
        ["Alula Test", "未提交"]
    );
    repo.stage(p).unwrap();
    assert_eq!(
        repo.file_authors(&DiffTarget::Staged, p).unwrap(),
        ["Alula Test", "未提交"]
    );
    repo.commit("new").unwrap();
    for target in [
        DiffTarget::Commit("HEAD".into()),
        DiffTarget::Between {
            old: "HEAD~1".into(),
            new: "HEAD".into(),
        },
    ] {
        assert_eq!(
            repo.file_authors(&target, p).unwrap(),
            ["Alula Test", "Other"]
        );
    }
    assert_eq!(
        repo.file_authors(&DiffTarget::Commit("HEAD~2".into()), p)
            .unwrap(),
        ["无此文件", "Alula Test"]
    );
}

#[test]
fn personal_branch_history_attributes_displayed_bytes_only() {
    let (dir, r) = fixture();
    let path = Path::new("main.go");
    let [Some(author), Some(committer)] = r.user_identities() else {
        panic!("missing identity")
    };
    assert!(author.starts_with("Alula Test <") && author.ends_with('>'));
    assert_eq!(author, committer);
    fs::write(dir.path().join(path), "a\n").unwrap();
    r.stage(path).unwrap();
    r.commit("base").unwrap();
    git(dir.path(), &["checkout", "-b", "next"]);
    fs::write(dir.path().join(path), "a\nb\n").unwrap();
    r.stage(path).unwrap();
    r.commit("new").unwrap();
    let mine = r.personal_branch_commits().unwrap();
    let lines = r.blame_displayed(path, b"a\nb\nlocal\n").unwrap();
    assert!(!mine.contains(&lines[0].id));
    assert!(mine.contains(&lines[1].id));
    assert!(lines[2].uncommitted);
}

#[test]
fn sidebar_separates_index_and_worktree_and_rejects_stale_commit() {
    let (_dir, repo) = fixture();
    let p = Path::new("tab\t名字.txt");
    fs::write(repo.root().join(p), "first\n").unwrap();
    repo.stage(p).unwrap();
    let first = repo.snapshot().unwrap();
    assert_eq!(first.review.lines(p, true), Some((1, 0)));
    repo.commit_reviewed("initial", first.review.index().unwrap(), "main")
        .unwrap();
    fs::write(repo.root().join(p), "second\n").unwrap();
    repo.stage(p).unwrap();
    fs::write(repo.root().join(p), "second\nthird\n").unwrap();
    let snap = repo.snapshot().unwrap();
    assert_eq!(snap.review.lines(p, true), Some((1, 1)));
    assert_eq!(snap.review.lines(p, false), Some((1, 0)));
    let expected = snap.review.index().unwrap();
    assert!(
        repo.commit_reviewed("wrong branch", expected, "other")
            .is_err()
    );
    repo.stage(p).unwrap();
    assert!(repo.commit_reviewed("stale", expected, "main").is_err());
    assert_eq!(repo.history(0, 10).unwrap().len(), 1);
}

#[test]
fn containing_branches_include_ancestors_but_exclude_tags_and_aliases() {
    let (dir, r) = fixture();
    let root = dir.path();
    git(root, &["commit", "--allow-empty", "-m", "base"]);
    let base = r.history(0, 1).unwrap()[0].id.clone();
    git(root, &["branch", "release/测试"]);
    git(root, &["commit", "--allow-empty", "-m", "latest"]);
    let latest = r.history(0, 1).unwrap()[0].id.clone();
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(root, &["tag", "v1"]);
    let names = |id: &str| {
        r.branches_containing(id)
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&base),
        [
            "refs/heads/main",
            "refs/heads/release/测试",
            "refs/remotes/origin/main"
        ]
    );
    assert_eq!(
        names(&latest),
        ["refs/heads/main", "refs/remotes/origin/main"]
    );
    assert_eq!(
        r.history_scope(None).unwrap().labels(&base),
        ["release/测试"]
    );
    assert!(r.branches_containing("--all").is_err());
    git(root, &["switch", "--detach"]);
    git(root, &["commit", "--allow-empty", "-m", "detached"]);
    assert!(names("HEAD").is_empty());
}

#[test]
fn history_pins_all_branch_tips_across_pages_and_ignores_notes() {
    let (dir, r) = fixture();
    let path = Path::new("app.txt");
    fs::write(dir.path().join(path), "base\n").unwrap();
    r.stage(path).unwrap();
    r.commit("base").unwrap();
    git(dir.path(), &["switch", "-c", "other"]);
    git(dir.path(), &["config", "user.name", "Other User"]);
    fs::write(dir.path().join(path), "other\n").unwrap();
    r.stage(path).unwrap();
    r.commit("side commit").unwrap();
    git(dir.path(), &["tag", "-a", "release", "-m", "release"]);
    git(
        dir.path(),
        &["update-ref", "refs/remotes/origin/other", "HEAD"],
    );
    git(dir.path(), &["switch", "main"]);
    git(
        dir.path(),
        &["notes", "--ref=testing", "add", "-m", "ignore"],
    );
    let log = r.history_scope(None).unwrap();
    let first = r.history_page(&log, 0, 1, "").unwrap();
    git(
        dir.path(),
        &["commit", "--allow-empty", "-m", "after snapshot"],
    );
    let rest = r.history_page(&log, 1, 10, "").unwrap();
    assert_eq!(first[0].subject, "side commit");
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].subject, "base");
    assert_eq!(log.labels(&first[0].id).len(), 3);
    assert_eq!(
        r.history_page(&log, 0, 10, "author:Other").unwrap().len(),
        1
    );
    assert_eq!(r.history_page(&log, 0, 10, "side").unwrap().len(), 1);
    assert_eq!(
        r.history_page(&log, 0, 10, "path:app.txt").unwrap().len(),
        2
    );
    assert_eq!(
        r.history_page(&log, 0, 10, "oTheR usEr").unwrap()[0].id,
        first[0].id
    );
    assert_eq!(
        r.history_page(&log, 0, 1, &first[0].email).unwrap()[0].id,
        first[0].id
    );
    assert_eq!(
        r.history_page(&log, 1, 1, &first[0].email).unwrap()[0].id,
        rest[0].id
    );
    let hash = &first[0].id[..9];
    assert_eq!(r.history_page(&log, 0, 10, hash).unwrap().len(), 1);
    let main = r.history_scope(Some("refs/heads/main")).unwrap();
    assert!(r.history_page(&main, 0, 10, hash).unwrap().is_empty());
    assert!(r.history_page(&main, 0, 10, "side").unwrap().is_empty());
    let target = DiffTarget::Between {
        old: rest[0].id.clone(),
        new: first[0].id.clone(),
    };
    let [left, right] = r.diff_blame(&target, path, [b"base\n", b"other\n"]);
    assert_eq!(left.unwrap()[0].author, "Alula Test");
    assert_eq!(right.unwrap()[0].author, "Other User");
}

#[test]
fn history_search_unions_author_and_message_before_paging() {
    let (dir, repo) = fixture();
    for (name, message) in [
        ("One", "keyword"),
        ("Keyword", "two"),
        ("Keyword", "keyword"),
    ] {
        git(dir.path(), &["config", "user.name", name]);
        git(dir.path(), &["commit", "--allow-empty", "-m", message]);
    }
    let scope = repo.history_scope(None).unwrap();
    let all = repo.history_page(&scope, 0, 5, "").unwrap();
    let matches = repo.history_page(&scope, 0, 5, "KEYWORD").unwrap();
    assert_eq!(matches.len(), 3);
    for (page, commit) in all.iter().enumerate() {
        assert_eq!(matches[page].id, commit.id);
        assert_eq!(
            repo.history_page(&scope, page, 1, "keyword").unwrap()[0].id,
            commit.id
        );
    }
}

#[test]
fn source_menu_range_history() {
    let (_dir, repo) = fixture();
    let p = Path::new("a [1].txt");
    for (msg, text) in [
        ("base", "one\ntwo\nthree\n"),
        ("selected", "one\nchanged\nthree\n"),
        ("outside", "ONE\nchanged\nthree\n"),
    ] {
        fs::write(repo.root().join(p), text).unwrap();
        repo.stage(p).unwrap();
        repo.commit(msg).unwrap();
    }
    let scope = repo.history_scope(Some("HEAD")).unwrap();
    let log = |skip| {
        repo.history_page(&scope, skip, 1, "lines:2-3:a [1].txt")
            .unwrap()
    };
    assert_eq!(log(0).first().map(|c| c.subject.as_str()), Some("selected"));
    assert_eq!(log(1)[0].subject, "base");
    assert!(log(2).is_empty());
    fs::write(repo.root().join(p), "prefix\nONE\nchanged\nthree\n").unwrap();
    repo.stage(p).unwrap();
    repo.commit("shift").unwrap();
    let revisions = repo.line_changes("HEAD", p, 3, 3).unwrap();
    assert_eq!(revisions.len(), 2);
    assert_eq!(revisions[0].0.subject, "selected");
    assert!(revisions[0].1.contains("-two\n+changed"));
    assert!(!revisions[0].1.contains("three"));
    assert_eq!(revisions[1].0.subject, "base");
    assert!(revisions[1].1.contains("+two"));
    git(repo.root(), &["mv", "a [1].txt", "改名.txt"]);
    repo.commit("rename").unwrap();
    let renamed = repo
        .line_changes("HEAD", Path::new("改名.txt"), 3, 3)
        .unwrap();
    assert_eq!(renamed.len(), 2);
    assert_eq!(renamed[0].0.id, revisions[0].0.id);
    assert!(repo.line_changes("HEAD", p, 3, 2).is_err());
    assert!(repo.line_changes("HEAD", Path::new("../a"), 1, 2).is_err());
    assert!(
        repo.history_page(&scope, 0, 10, "lines:4-2:a [1].txt")
            .is_err()
    );
    assert!(repo.history_page(&scope, 0, 10, "lines:1-2:../a").is_err());
}

#[test]
fn branch_worktree_tracks_remote_and_rejects_missing_directory() {
    let (dir, repo) = fixture();
    fs::write(dir.path().join("a"), "test").unwrap();
    repo.stage(Path::new("a")).unwrap();
    repo.commit("initial").unwrap();
    let tmp = tempdir().unwrap();
    let linked = tmp.path().canonicalize().unwrap().join("linked tree");
    git(
        dir.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature/topic",
            linked.to_str().unwrap(),
        ],
    );
    git(dir.path(), &["branch", "feature/other"]);
    git(dir.path(), &["remote", "add", "origin", "."]);
    git(
        dir.path(),
        &["update-ref", "refs/remotes/origin/topic", "HEAD"],
    );
    git(
        dir.path(),
        &["branch", "--set-upstream-to=origin/topic", "feature/topic"],
    );
    for name in ["refs/heads/feature/topic", "refs/remotes/origin/topic"] {
        assert_eq!(repo.branch_worktree(name).unwrap().as_ref(), Some(&linked));
    }
    assert!(
        repo.branch_worktree("refs/heads/feature/other")
            .unwrap()
            .is_none()
    );
    assert!(
        repo.branch_worktree("refs/tags/feature/topic")
            .unwrap()
            .is_none()
    );
    fs::rename(&linked, tmp.path().join("moved")).unwrap();
    assert!(repo.branch_worktree("refs/heads/feature/topic").is_err());
    assert_eq!(repo.snapshot().unwrap().branch, "main");
}

#[test]
fn reviewed_files_bulk_and_rollback_protect_index_and_new_edits() {
    let (_dir, repo) = fixture();
    let root = repo.root();
    let paths = ["[x].go", "x.go", "gone.go"];
    for p in paths {
        fs::write(root.join(p), p).unwrap();
    }
    let first = repo.status().unwrap();
    repo.toggle_files(&first, false).unwrap();
    repo.toggle_files(&repo.status().unwrap(), true).unwrap();
    assert_eq!(repo.status().unwrap(), first);
    repo.toggle_files(&first, false).unwrap();
    repo.commit("base").unwrap();
    fs::write(root.join(paths[0]), "staged").unwrap();
    repo.stage(Path::new(paths[0])).unwrap();
    fs::write(root.join(paths[0]), "working").unwrap();
    fs::write(root.join(paths[1]), "outside filter").unwrap();
    fs::remove_file(root.join(paths[2])).unwrap();
    fs::write(root.join("new"), "keep").unwrap();
    let files = vec![paths[0].into(), paths[2].into()];
    assert!(repo.review_rollback(&["new".into()]).is_err());
    assert!(repo.review_rollback(&[]).is_err());
    let stale = repo.review_rollback(&files).unwrap();
    fs::write(root.join(paths[0]), "later").unwrap();
    assert!(repo.rollback_reviewed(stale).is_err());
    assert!(!root.join(paths[2]).exists());
    assert_eq!(fs::read(root.join(paths[0])).unwrap(), b"later");
    repo.rollback_reviewed(repo.review_rollback(&files).unwrap())
        .unwrap();
    assert_eq!(fs::read(root.join(paths[0])).unwrap(), b"staged");
    assert_eq!(fs::read(root.join(paths[1])).unwrap(), b"outside filter");
    assert_eq!(fs::read(root.join(paths[2])).unwrap(), b"gone.go");
    assert_eq!(fs::read(root.join("new")).unwrap(), b"keep");
    assert_eq!(
        repo.diff(&DiffTarget::Staged, Path::new(paths[0]))
            .unwrap()
            .new
            .unwrap(),
        b"staged"
    );
}

#[test]
fn checked_commit_unborn_rejects_stale_files_and_keeps_other_staged() {
    let (_dir, repo) = fixture();
    let root = repo.root();
    fs::write(root.join("new [1]"), "a").unwrap();
    fs::write(root.join("other"), "b").unwrap();
    repo.stage(Path::new("other")).unwrap();
    let files = [std::path::PathBuf::from("new [1]")].into_iter().collect();
    let reviewed = repo.snapshot().unwrap();
    fs::write(root.join("new [1]"), "changed").unwrap();
    assert!(repo.commit_selected("stale", &reviewed, &files).is_err());
    let reviewed = repo.snapshot().unwrap();
    repo.commit_selected("initial", &reviewed, &files).unwrap();
    assert_eq!(
        repo.read_revision("HEAD", Path::new("new [1]")).unwrap(),
        b"changed"
    );
    assert!(repo.read_revision("HEAD", Path::new("other")).is_err());
    assert_eq!(repo.status().unwrap()[0].index, 'A');
}

#[cfg(unix)]
#[test]
fn checked_commit_failed_hook_leaves_no_intent_entries() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, repo) = fixture();
    let root = repo.root();
    fs::write(root.join("new"), "a").unwrap();
    let hook = root.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    let before = repo.snapshot().unwrap();
    let files = [std::path::PathBuf::from("new")].into_iter().collect();
    assert!(repo.commit_selected("rejected", &before, &files).is_err());
    assert_eq!(repo.status().unwrap(), before.changes);
    assert_eq!(fs::read(root.join("new")).unwrap(), b"a");
}

#[test]
fn checked_commit_keeps_unrelated_review_and_rejects_replaced_index_entry() {
    let (_dir, repo) = fixture();
    let path = Path::new("one");
    fs::write(repo.root().join(path), "old").unwrap();
    repo.stage(path).unwrap();
    let first = repo.snapshot().unwrap();
    fs::write(repo.root().join("two"), "other").unwrap();
    repo.stage(Path::new("two")).unwrap();
    let second = repo.snapshot().unwrap();
    assert!(second.same_change(&first, path, true));
    fs::write(repo.root().join(path), "new").unwrap();
    repo.stage(path).unwrap();
    assert!(!repo.snapshot().unwrap().same_change(&second, path, true));
    let files = [path.to_owned()].into_iter().collect();
    assert!(repo.commit_selected("stale", &second, &files).is_err());
    repo.commit_selected("selected", &repo.snapshot().unwrap(), &files)
        .unwrap();
    assert_eq!(repo.read_revision("HEAD", path).unwrap(), b"new");
    assert!(repo.read_revision("HEAD", Path::new("two")).is_err());
}

#[test]
fn reviewed_files_resolution_batch_checks_index_and_disk_before_staging() {
    let (dir, repo) = fixture();
    let file = Path::new("merge.txt");
    let write = |text: &str| fs::write(dir.path().join(file), text).unwrap();
    write("base\n");
    repo.stage(file).unwrap();
    repo.commit("base").unwrap();
    git(dir.path(), &["switch", "-qc", "codex/other"]);
    write("other\n");
    repo.stage(file).unwrap();
    repo.commit("other").unwrap();
    git(dir.path(), &["switch", "-q", "main"]);
    write("current\n");
    repo.stage(file).unwrap();
    repo.commit("current").unwrap();
    let merge = Command::new("git")
        .current_dir(dir.path())
        .args(["merge", "--no-commit", "codex/other"])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    let other = Path::new("extra.txt");
    fs::write(dir.path().join(other), "extra").unwrap();
    let files = repo.status().unwrap();
    let versions = repo.conflict_versions(file).unwrap();
    let mut approved = std::collections::BTreeMap::from([(
        file.to_owned(),
        (versions.clone(), "result\n".to_owned()),
    )]);
    assert!(repo.toggle_files(&files, false).is_err());
    assert!(
        repo.toggle_reviewed_files(&files, false, &approved)
            .is_err()
    );
    assert_eq!(repo.status().unwrap(), files);
    write("result\n");
    approved.get_mut(file).unwrap().0.ours = None;
    assert!(
        repo.toggle_reviewed_files(&files, false, &approved)
            .is_err()
    );
    assert_eq!(repo.status().unwrap(), files);
    approved.get_mut(file).unwrap().0 = versions;
    repo.toggle_reviewed_files(&files, false, &approved)
        .unwrap();
    assert_eq!(
        repo.diff(&DiffTarget::Staged, file).unwrap().new.unwrap(),
        b"result\n"
    );
    assert_eq!(
        repo.diff(&DiffTarget::Staged, other).unwrap().new.unwrap(),
        b"extra"
    );
    assert!(
        repo.status()
            .unwrap()
            .iter()
            .all(|c| !c.conflicted() && c.in_scope(true))
    );
}

#[test]
fn conflict_blame_checks_stage_against_history_when_head_lacks_the_file() {
    let (dir, repo) = fixture();
    let path = Path::new("nested name.go");
    git(dir.path(), &["commit", "--allow-empty", "-qm", "base"]);
    git(dir.path(), &["switch", "-qc", "codex/other"]);
    fs::write(dir.path().join(path), "package demo\n").unwrap();
    repo.stage(path).unwrap();
    git(dir.path(), &["commit", "-qm", "original"]);
    git(dir.path(), &["switch", "-q", "main"]);
    let lines = repo.conflict_blame(path, true, b"package demo\n").unwrap();
    assert_eq!(lines[0].author, "Alula Test");
    assert!(
        repo.conflict_blame(path, true, b"something else\n")
            .is_err()
    );
}

#[test]
fn background_status_does_not_rewrite_the_git_index() {
    let (_dir, repo) = fixture();
    let path = repo.root().join("tracked.txt");
    fs::write(&path, "same content\n").unwrap();
    repo.stage(Path::new("tracked.txt")).unwrap();
    repo.commit("base").unwrap();
    let index = repo.root().join(".git/index");
    let before = fs::read(&index).unwrap();
    // A different mtime forces Git to recheck content and potentially refresh
    // the cached stat data, even though there are no working tree changes.
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86400))
        .unwrap();
    assert!(repo.status().unwrap().is_empty());
    assert!(
        fs::read(&index).unwrap() == before,
        "read-only status refreshed the index"
    );
}

#[test]
fn tracking_counts_follow_only_the_current_remote_upstream() {
    let (dir, repo) = fixture();
    let root = dir.path();
    let counts = || {
        repo.snapshot()
            .unwrap()
            .review
            .tracking
            .map(|t| (t.behind, t.ahead))
    };
    assert_eq!(counts(), None);
    git(root, &["commit", "--allow-empty", "-m", "base"]);
    git(root, &["branch", "other"]);
    git(root, &["branch", "--set-upstream-to=other"]);
    assert_eq!(counts(), None);
    git(root, &["remote", "add", "origin", "."]);
    let upstream = "refs/remotes/origin/custom";
    git(root, &["update-ref", upstream, "HEAD"]);
    git(root, &["branch", "--set-upstream-to=origin/custom"]);
    assert_eq!(counts(), Some((0, 0)));
    git(root, &["switch", "other"]);
    git(root, &["commit", "--allow-empty", "-m", "one"]);
    git(root, &["commit", "--allow-empty", "-m", "two"]);
    git(root, &["update-ref", upstream, "HEAD"]);
    git(root, &["switch", "main"]);
    assert_eq!(counts(), Some((2, 0)));
    git(root, &["commit", "--allow-empty", "-m", "local"]);
    assert_eq!(counts(), Some((2, 1)));
    let snapshot = repo.snapshot().unwrap();
    let tip = repo.history(0, 1).unwrap().remove(0);
    assert!(snapshot.review.unpushed(&tip.id));
    git(root, &["switch", "--detach"]);
    assert_eq!(counts(), None);
    git(root, &["switch", "main"]);
    git(root, &["update-ref", "-d", upstream]);
    assert_eq!(counts(), None);
}

#[cfg(unix)]
#[test]
fn diff_reads_blobs_and_patch_concurrently_without_mixing_versions() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, repo) = fixture();
    let path = Path::new("ü [a].txt");
    let file = dir.path().join(path);
    for text in ["base", "head", "index", "worktree"] {
        fs::write(&file, format!("{text}\n")).unwrap();
        if text != "worktree" {
            repo.stage(path).unwrap();
        }
        if matches!(text, "base" | "head") {
            repo.commit(text).unwrap();
        }
    }
    // Hold each blob read until the patch command has started. Avoid a
    // millisecond performance threshold on shared build machines.
    let wrapper = dir.path().join(".git/test-git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
case " $* " in
  *" diff "*) touch .git/patch-started ;;
  *" cat-file "*)
    for i in $(seq 1 100); do
      if test -f .git/patch-started; then exec git "$@"; fi
      sleep 0.02
    done
    exit 2 ;;
esac
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let parallel = Repository::open_with_git(dir.path(), wrapper).unwrap();
    for (target, before, after) in [
        (DiffTarget::Working, "index", "worktree"),
        (DiffTarget::Staged, "head", "index"),
        (DiffTarget::Commit("HEAD".into()), "base", "head"),
        (
            DiffTarget::Between {
                old: "HEAD^".into(),
                new: "HEAD".into(),
            },
            "base",
            "head",
        ),
    ] {
        let diff = parallel.diff(&target, path).unwrap();
        assert_eq!(diff.old.unwrap(), format!("{before}\n").as_bytes());
        assert_eq!(diff.new.unwrap(), format!("{after}\n").as_bytes());
        assert!(
            String::from_utf8(diff.patch)
                .unwrap()
                .contains(&format!("-{before}\n+{after}\n"))
        );
        fs::remove_file(dir.path().join(".git/patch-started")).unwrap();
    }
}

#[test]
fn listed_trees_keep_their_revisions_when_head_moves() {
    let (_dir, repo) = fixture();
    let path = Path::new("source.txt");
    let commit = |value: &str| {
        fs::write(repo.root().join(path), value).unwrap();
        repo.stage(path).unwrap();
        repo.commit(value).unwrap();
    };
    commit("first");
    commit("second");
    let target = DiffTarget::Commit("HEAD".into());
    let (trees, files) = repo.list_diff_trees(&target).unwrap();
    assert_eq!(files, [path]);
    commit("third");
    let pinned = repo.diff_trees(&trees, path).unwrap();
    assert_eq!(pinned.old.unwrap(), b"first");
    assert_eq!(pinned.new.unwrap(), b"second");
    assert_eq!(repo.diff(&target, path).unwrap().new.unwrap(), b"third");
}

#[test]
fn changing_worktree_and_index_contents_invalidates_unchanged_status_paths() {
    let (tmp, repo) = fixture();
    let file = tmp.path().join("extra.go");
    fs::write(&file, "package demo\n").unwrap();
    let initial = repo.snapshot().unwrap();
    assert!(initial.same_local_changes(&repo.snapshot().unwrap()));
    fs::write(&file, "package demo\nfunc New() {}\n").unwrap();
    let modified = repo.snapshot().unwrap();
    assert_eq!(initial.changes, modified.changes);
    assert!(!modified.same_local_changes(&initial));
    git(tmp.path(), &["add", "extra.go"]);
    let staged = repo.snapshot().unwrap();
    fs::write(&file, "package demo\nfunc Alt() {}\n").unwrap();
    git(tmp.path(), &["add", "extra.go"]);
    let restaged = repo.snapshot().unwrap();
    assert_eq!(restaged.changes, staged.changes);
    assert!(!restaged.same_local_changes(&staged));
}

#[test]
fn workbench_manage_linked_trees_without_force_or_branch_deletion() {
    let (_dir, repo) = fixture();
    fs::write(repo.root().join(".gitignore"), "ignored\n").unwrap();
    repo.stage(Path::new(".gitignore")).unwrap();
    repo.commit("initial").unwrap();
    let tmp = tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("linked tree");
    assert!(repo.create_worktree(&path, "main", None).is_err());
    assert!(repo.create_worktree(&path, "missing", None).is_err());
    assert!(
        repo.create_worktree(&path, "bad name", Some("HEAD"))
            .is_err()
    );
    assert!(
        repo.create_worktree(&path, "topic", Some("--help"))
            .is_err()
    );
    assert!(!path.exists());
    repo.create_worktree(&path, "topic", Some("main")).unwrap();
    let linked = Repository::open(&path).unwrap();
    assert_eq!(linked.snapshot().unwrap().branch, "topic");
    assert!(linked.remove_worktree(repo.root()).is_err());
    assert!(linked.remove_worktree(&path).is_err());
    assert!(repo.remove_worktree(tmp.path()).is_err());
    fs::write(path.join("draft"), "keep").unwrap();
    assert!(repo.remove_worktree(&path).is_err());
    fs::remove_file(path.join("draft")).unwrap();
    fs::write(path.join("ignored"), "private").unwrap();
    assert!(repo.remove_worktree(&path).is_err());
    fs::remove_file(path.join("ignored")).unwrap();
    fs::write(path.join(".gitignore"), "edited").unwrap();
    assert!(repo.remove_worktree(&path).is_err());
    fs::write(path.join(".gitignore"), "ignored\n").unwrap();
    git(repo.root(), &["worktree", "lock", path.to_str().unwrap()]);
    assert!(repo.remove_worktree(&path).is_err());
    git(repo.root(), &["worktree", "unlock", path.to_str().unwrap()]);
    repo.remove_worktree(&path).unwrap();
    assert!(!path.exists());
    repo.create_worktree(&path, "topic", None).unwrap();
    assert_eq!(
        repo.branch_worktree("refs/heads/topic").unwrap(),
        Some(path.clone())
    );
    repo.remove_worktree(&path).unwrap();
    assert_eq!(repo.worktrees().unwrap(), [repo.root()]);
}

#[test]
fn workbench_relative_tree_targets_follow_the_open_repository() {
    let (_dir, repo) = fixture();
    fs::write(repo.root().join("tracked"), "first").unwrap();
    repo.stage(Path::new("tracked")).unwrap();
    repo.commit("initial").unwrap();
    let tmp = tempdir().unwrap();
    let parent = tmp.path().canonicalize().unwrap();
    let sibling = parent.join("sibling folder");
    let linked = parent.join("checkout");
    repo.create_worktree(&linked, "other", Some("HEAD"))
        .unwrap();
    let other = Repository::open(&linked).unwrap();
    assert!(
        other
            .create_worktree(Path::new(""), "empty", Some("HEAD"))
            .is_err()
    );
    assert!(
        other
            .create_worktree(Path::new("."), "same", Some("HEAD"))
            .is_err()
    );
    other
        .create_worktree(
            Path::new("../sibling folder"),
            "next",
            Some("refs/heads/main"),
        )
        .unwrap();
    assert_eq!(
        repo.branch_worktree("refs/heads/next").unwrap(),
        Some(sibling.clone())
    );
    assert_eq!(
        fs::read_to_string(sibling.join("tracked")).unwrap(),
        "first"
    );
    repo.remove_worktree(&sibling).unwrap();
    repo.remove_worktree(&linked).unwrap();
}

#[test]
fn workbench_tree_metadata_distinguishes_folders_branches_and_detached_heads() {
    let (_dir, repo) = fixture();
    fs::write(repo.root().join("file"), "source").unwrap();
    repo.stage(Path::new("file")).unwrap();
    repo.commit("initial").unwrap();
    let tmp = tempdir().unwrap();
    let linked = tmp.path().canonicalize().unwrap().join("unrelated folder");
    repo.create_worktree(&linked, "feature/中文", Some("main"))
        .unwrap();
    let entries = repo.worktree_entries().unwrap();
    assert_eq!(entries[0].branch.as_deref(), Some("main"));
    assert_eq!(entries[1].path, linked);
    assert_eq!(entries[1].branch.as_deref(), Some("feature/中文"));
    git(&linked, &["switch", "--detach"]);
    let detached = repo.worktree_entries().unwrap().remove(1);
    assert!(detached.branch.is_none());
    assert!(detached.head.is_some());
    assert_eq!(detached.head, entries[0].head);
    repo.remove_worktree(&linked).unwrap();
}

#[test]
fn worktree_report_uses_local_ancestry_and_counts_dirty_merged_checkouts() {
    use alula_core::WorktreeRelation::*;
    let (_dir, repo) = fixture();
    let root = repo.root();
    git(root, &["commit", "--allow-empty", "-qm", "base"]);
    let tmp = tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("from CLI");
    git(
        root,
        &["worktree", "add", "-b", "topic", path.to_str().unwrap()],
    );
    let linked = || repo.worktree_report().unwrap().0.pop().unwrap();
    assert_eq!(linked().relation, Equal("main".into()));
    fs::write(path.join("file"), "topic").unwrap();
    git(&path, &["add", "file"]);
    git(&path, &["commit", "-qm", "topic"]);
    git(root, &["merge", "--squash", "topic"]);
    git(root, &["commit", "-qm", "squashed"]);
    assert_eq!(linked().relation, Unknown);
    git(root, &["merge", "--no-ff", "-qm", "real ancestry", "topic"]);
    fs::write(path.join("file"), "edited").unwrap();
    fs::write(path.join("new"), "new").unwrap();
    let t = linked();
    assert_eq!(t.path, path);
    assert_eq!(t.relation, Merged("main".into()));
    assert_eq!(t.changes, Some(2));
    assert!(repo.remove_worktree(&path).is_err());
    assert!(path.join("new").exists());
    git(root, &["branch", "-m", "trunk"]);
    assert_eq!(linked().relation, Merged("trunk".into()));
    git(root, &["switch", "--detach"]);
    assert_eq!(linked().relation, Unknown);
}

#[test]
fn failed_stash_restore_and_changed_target_preserve_stash() {
    let (_dir, repo) = fixture();
    let root = repo.root();
    let file = root.join("file");
    fs::write(&file, "base\n").unwrap();
    git(root, &["add", "file"]);
    git(root, &["commit", "-qm", "base"]);
    fs::write(&file, "stash\n").unwrap();
    repo.stash_save("work").unwrap();
    let id = repo.stashes().unwrap()[0].id.clone();
    git(root, &["switch", "-c", "different"]);
    assert!(repo.restore_stash_to(&id, "main", true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "base\n");
    fs::write(&file, "different\n").unwrap();
    git(root, &["commit", "-qam", "conflict"]);
    assert!(repo.restore_stash_to(&id, "different", true).is_err());
    assert_eq!(repo.stashes().unwrap()[0].id, id);
    assert!(repo.status().unwrap().iter().any(|f| f.conflicted()));
}

#[test]
fn stash_lists_index_only_changes_and_prefers_net_worktree_diff() {
    let (_dir, repo) = fixture();
    let root = repo.root();
    for name in ["a", "both", "deleted"] {
        fs::write(root.join(name), "base\n").unwrap();
    }
    git(root, &["add", "."]);
    repo.commit("base").unwrap();
    for name in ["a", "both"] {
        fs::write(root.join(name), "index\n").unwrap();
    }
    git(root, &["add", "a", "both"]);
    git(root, &["restore", "--worktree", "--source=HEAD", "--", "a"]);
    fs::write(root.join("both"), "worktree\n").unwrap();
    fs::remove_file(root.join("deleted")).unwrap();
    fs::write(root.join("new"), "untracked\n").unwrap();
    git(root, &["stash", "push", "-u"]);
    let id = &repo.stashes().unwrap()[0].id;
    let paths = repo.stash_files(id).unwrap();
    assert_eq!(paths, ["a", "both", "deleted", "new"].map(Path::new));
    let preview = |name: &str| repo.stash_preview(id, Path::new(name)).unwrap();
    let staged = preview("a");
    assert_eq!(staged.old.unwrap(), b"base\n");
    assert_eq!(staged.new.unwrap(), b"index\n");
    assert!(!staged.patch.is_empty());
    assert_eq!(preview("both").new.unwrap(), b"worktree\n");
    assert_eq!(preview("deleted").new, None);
    assert_eq!(preview("new").new.unwrap(), b"untracked\n");
    assert!(repo.status().unwrap().is_empty());
    repo.stash_apply(id).unwrap();
    assert_eq!(
        repo.diff(&DiffTarget::Staged, Path::new("a"))
            .unwrap()
            .new
            .unwrap(),
        b"index\n"
    );
}

#[test]
fn stash_noop_and_duplicate_removal_are_safe() {
    let (_dir, repo) = fixture();
    let root = repo.root();
    git(root, &["commit", "--allow-empty", "-qm", "base"]);
    assert!(repo.stash_save("empty").is_err());
    for name in ["a", "b"] {
        fs::write(root.join(name), name).unwrap();
        repo.stash_save("same message").unwrap();
    }
    let list = repo.stashes().unwrap();
    let (b, a) = (&list[0].id, &list[1].id);
    assert!(repo.stash_save("empty").is_err());
    assert_eq!(repo.stashes().unwrap().len(), 2);
    git(root, &["stash", "store", "-m", "A copy", a]);
    assert!(repo.stash_drop(a).is_err());
    assert!(repo.stash_pop(a).is_err());
    assert!(repo.status().unwrap().is_empty());
    let unchanged = repo.stashes().unwrap();
    assert_eq!(unchanged.len(), 3);
    assert_eq!(unchanged[0].message, "A copy");
    assert_eq!(unchanged[2].id, *a);
    repo.stash_drop(b).unwrap();
    assert_eq!(repo.stashes().unwrap().len(), 2);
    repo.stash_apply(a).unwrap();
    assert!(root.join("a").exists());
}
