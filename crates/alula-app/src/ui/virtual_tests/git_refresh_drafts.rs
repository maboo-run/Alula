use super::compare::{git, repository};
use super::*;
use std::{fs, time::Duration};

#[gpui::test]
fn git_refresh_keeps_unsaved_input_and_does_not_scan_the_worktree(cx: &mut TestAppContext) {
    let local = repository();
    let root = local.path().canonicalize().unwrap();
    let bare = tempfile::tempdir().unwrap();
    let path = bare.path().to_str().unwrap();
    git(&root, &["clone", "--bare", "--local", "-q", ".", path]);
    git(&root, &["remote", "add", "team", path]);
    git(&root, &["fetch", "team"]);
    git(&root, &["branch", "--set-upstream-to=team/base"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    let id = std::str::from_utf8(&head).unwrap().trim();
    let base = git(&root, &["rev-parse", "base"]);
    let disk = fs::read(root.join("b.txt")).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.refresh_seconds = 0;
            s.settings.periodic_fetch_minutes = 1;
            s.settings.auto_save_seconds = 0;
            s.open(root.clone(), cx);
        })
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    click(win, "source-lock");
    win.simulate_keystrokes("cmd-a");
    win.simulate_input("unsaved draft");
    fs::write(root.join("outside.txt"), "new").unwrap();
    let refresh = win.update(|_, cx| view.read(cx).last_refresh);
    let check = |win: &mut gpui::VisualTestContext, ahead: usize| {
        win.update(|w, cx| {
            view.update(cx, |s, cx| {
                assert!(s.tools.modified && s.tools.editing);
                s.last_fetch -= Duration::from_secs(61);
                s.poll(w, cx);
                assert!(s.remote_check.is_some() && !s.busy);
            })
        });
        poll_until(&view, win, |s| {
            s.remote_check.is_none() && s.automatic_refresh.is_none()
        });
        win.update(|_, cx| {
            let s = view.read(cx);
            let snapshot = s.snapshot.as_ref().unwrap();
            let counts = snapshot.review.tracking.as_ref().unwrap();
            assert_eq!((counts.ahead, counts.behind), (ahead, 0));
            assert_eq!(snapshot.review.unpushed(id), ahead == 1);
            assert_eq!(s.last_refresh, refresh);
            assert!(!s.files.iter().any(|p| p.ends_with("outside.txt")));
            assert_eq!(s.reader.read(cx).value().as_str(), "unsaved draft");
            assert!(s.tools.modified && s.tools.editing);
        });
    };
    git(bare.path(), &["update-ref", "refs/heads/base", id]);
    check(win, 0);
    // A fetch done elsewhere also needs to reach the badges when local polling is off.
    git(
        bare.path(),
        &[
            "update-ref",
            "refs/heads/base",
            std::str::from_utf8(&base).unwrap().trim(),
        ],
    );
    git(&root, &["fetch", "team"]);
    check(win, 1);
    assert_eq!(fs::read(root.join("b.txt")).unwrap(), disk);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
}
