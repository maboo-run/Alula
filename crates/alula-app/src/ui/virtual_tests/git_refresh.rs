use super::compare::{git, repository};
use super::config::{configured_workspace, reveal_tool};
use super::*;
use std::fs;
use std::time::{Duration, Instant};

fn enter_interval(win: &mut gpui::VisualTestContext, id: &'static str, value: &str) {
    reveal_tool(win, id);
    click(win, id);
    win.simulate_keystrokes("cmd-a");
    win.simulate_input(value);
    win.simulate_keystrokes("enter");
    win.run_until_parked();
}

#[gpui::test]
fn editable_intervals_persist_cancel_and_disable_independently(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let store = alula_platform::SettingsStore::new(tmp.path().join("settings.json"));
    fs::write(
        store.path(),
        r#"{"refresh_seconds":30,"periodic_fetch_minutes":0}"#,
    )
    .unwrap();
    let (view, win) = configured_workspace(cx, store.clone());
    win.simulate_resize(size(px(960.), px(610.)));
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-git");
    enter_interval(win, "refresh-seconds-number", "17");
    assert_eq!(store.load().unwrap().refresh_seconds, 17);
    enter_interval(win, "refresh-seconds-number", "abc");
    assert_eq!(store.load().unwrap().refresh_seconds, 17);
    click(win, "refresh-seconds-number");
    win.simulate_input("99");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        assert!(view.read(cx).page == Page::Settings);
        assert_eq!(view.read(cx).settings.refresh_seconds, 17);
    });
    reveal_tool(win, "auto-fetch");
    click(win, "auto-fetch");
    assert_eq!(store.load().unwrap().periodic_fetch_minutes, 5);
    enter_interval(win, "fetch-minutes-number", "2000");
    assert_eq!(store.load().unwrap().periodic_fetch_minutes, 1440);
    enter_interval(win, "fetch-minutes-number", "7");
    click(win, "fetch-minutes-plus");
    click(win, "fetch-minutes-minus");
    assert_eq!(store.load().unwrap().periodic_fetch_minutes, 7);
    enter_interval(win, "refresh-seconds-number", "0");
    assert_eq!(store.load().unwrap().refresh_seconds, 0);
    reveal_tool(win, "auto-fetch");
    click(win, "auto-fetch");
    assert_eq!(store.load().unwrap().periodic_fetch_minutes, 0);
    win.simulate_keystrokes("escape");
    assert!(win.simulate_close());

    let (other, win) = configured_workspace(cx, store.clone());
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-git");
    reveal_tool(win, "auto-fetch");
    click(win, "auto-fetch");
    win.update(|_, cx| {
        let settings = &other.read(cx).settings;
        assert_eq!(settings.periodic_fetch_minutes, 7);
        assert_eq!(settings.refresh_seconds, 0);
    });
    reveal_tool(win, "refresh-seconds-number");
    click(win, "refresh-seconds-number");
    win.simulate_input("23");
    click(win, "settings-general");
    assert_eq!(store.load().unwrap().refresh_seconds, 23);
}

#[gpui::test]
fn timer_updates_current_upstream_badges_without_pull_or_foreground_work(cx: &mut TestAppContext) {
    let local = repository();
    let root = local.path().canonicalize().unwrap();
    let bare = tempfile::tempdir().unwrap();
    let path = bare.path().to_str().unwrap();
    git(&root, &["clone", "--bare", "--local", "-q", ".", path]);
    git(&root, &["remote", "add", "team", path]);
    git(&root, &["fetch", "team"]);
    git(&root, &["branch", "--set-upstream-to=team/base"]);
    let before = git(&root, &["rev-parse", "HEAD"]);
    let status = git(&root, &["status", "--porcelain"]);
    let draft = fs::read(root.join("b.txt")).unwrap();
    let (view, win) = workspace(cx);
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.settings.refresh_seconds = 0;
            s.settings.periodic_fetch_minutes = 2;
            s.open(root.clone(), cx);
        });
    });
    poll_until(&view, win, |s| s.snapshot.is_some() && !s.busy);
    assert!(win.debug_bounds("branch-ahead-1").is_some());
    let new = git(
        bare.path(),
        &[
            "-c",
            "user.name=Team",
            "-c",
            "user.email=team@example.invalid",
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "base",
            "-m",
            "remote change",
        ],
    );
    git(
        bare.path(),
        &[
            "update-ref",
            "refs/heads/base",
            std::str::from_utf8(&new).unwrap().trim(),
        ],
    );
    win.update(|w, cx| {
        view.update(cx, |s, cx| {
            let early = Instant::now() - Duration::from_secs(60);
            s.last_fetch = early;
            s.poll(w, cx);
            assert_eq!(s.last_fetch, early);
            s.last_fetch -= Duration::from_secs(61);
            s.poll(w, cx);
            assert!(s.last_fetch > early);
            assert!(!s.busy, "background probes must not lock the workspace");
        });
    });
    poll_until(&view, win, |s| {
        s.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.review.tracking.as_ref())
            .is_some_and(|t| (t.behind, t.ahead) == (1, 1))
    });
    let up = win.debug_bounds("branch-ahead-1").unwrap();
    let down = win.debug_bounds("branch-behind-1").unwrap();
    assert!(down.right() <= up.left());
    win.simulate_click(down.center(), Modifiers::default());
    win.update(|_, cx| assert!(view.read(cx).overlay == Overlay::Branches));
    win.simulate_keystrokes("escape");
    assert_eq!(git(&root, &["rev-parse", "team/base"]), new);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), before);
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(fs::read(root.join("b.txt")).unwrap(), draft);
}
