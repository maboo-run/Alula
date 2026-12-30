use super::{CACHE_AGE, Duration, Feed, Instant, Page, RETRY_DELAY, Release, State};
use crate::ui::virtual_tests::{click, workspace};
use gpui::TestAppContext;

pub(super) fn feed() -> Feed {
    Feed {
        recent_only: false,
        releases: [
            (
                "0.4.9",
                "2026-12-29",
                include_str!("../../../../../docs/releases/0.4.9.md"),
            ),
            (
                "0.4.8",
                "2026-12-28",
                include_str!("../../../../../docs/releases/0.4.8.md"),
            ),
            (
                "0.4.7",
                "2026-12-28",
                include_str!("../../../../../docs/releases/0.4.7.md"),
            ),
        ]
        .into_iter()
        .map(|(version, date, body)| Release {
            version: version.into(),
            date: date.into(),
            body: body.into(),
        })
        .collect(),
    }
}

#[test]
fn cache_coalesces_requests_and_preserves_selection_after_refresh_or_failure() {
    let now = Instant::now();
    let mut state = State::default();
    assert!(state.cache.begin(now, false));
    assert!(!state.cache.begin(now, true));
    state.finish(Ok(feed()), now);
    assert_eq!(state.sections.len(), 5);
    state.select(1);
    assert!(
        !state
            .cache
            .begin(now + CACHE_AGE - Duration::from_secs(1), false)
    );
    assert!(state.cache.begin(now + CACHE_AGE, false));
    let mut fresh = feed();
    fresh.releases.insert(
        0,
        Release {
            version: "0.5.0".into(),
            date: "".into(),
            body: "".into(),
        },
    );
    state.finish(Ok(fresh), now + CACHE_AGE);
    assert_eq!(state.selected(), Some("0.4.8"));
    assert_eq!(state.index, 2);
    assert!(state.cache.begin(now + CACHE_AGE, true));
    state.finish(Err(anyhow::anyhow!("offline")), now + CACHE_AGE);
    assert!(state.cache.failed && !state.sections.is_empty());
    assert_eq!(state.selected(), Some("0.4.8"));
    assert!(!state.cache.begin(now + CACHE_AGE, false));
    assert!(state.cache.begin(now + CACHE_AGE + RETRY_DELAY, false));
    state.finish(
        Ok(Feed {
            releases: vec![],
            recent_only: false,
        }),
        now + CACHE_AGE + RETRY_DELAY,
    );
    assert!(state.selected().is_none() && state.sections.is_empty() && !state.cache.failed);
}

#[test]
fn recent_only_refresh_keeps_cached_older_versions_until_full_response() {
    let mut state = State::default();
    let now = Instant::now();
    state.finish(Ok(feed()), now);
    state.select(2);
    let mut recent = feed();
    recent.releases.truncate(1);
    recent.releases[0].version = "0.4.10".into();
    recent.recent_only = true;
    state.finish(Ok(recent.clone()), now);
    state.finish(Ok(recent.clone()), now);
    assert_eq!(state.selected(), Some("0.4.7"));
    assert_eq!(state.releases().len(), 4);
    recent.recent_only = false;
    state.finish(Ok(recent), now);
    assert_eq!(state.selected(), Some("0.4.10"));
    assert_eq!(state.releases().len(), 1);
}

#[gpui::test]
fn retry_refresh_and_keyboard_navigation_stay_in_the_log(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_keystrokes("cmd-,");
    click(win, "settings-about");
    win.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.changelog.finish(
                Err(anyhow::anyhow!("offline")),
                cx.background_executor().now(),
            );
        })
    });
    click(win, "about-changelog");
    click(win, "changelog-retry");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).changelog.selected(), Some("0.4.9")));
    win.simulate_keystrokes("down");
    win.update(|_, cx| assert_eq!(view.read(cx).changelog.selected(), Some("0.4.8")));
    click(win, "changelog-refresh");
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(view.read(cx).changelog.selected(), Some("0.4.8")));
    click(win, "ssh-local");
    win.update(|_, cx| assert!(view.read(cx).page == Page::Code));
    click(win, "changelog-tab");
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.page == Page::Code && !s.changelog.is_open());
    });
    assert!(win.opened_url().is_none());
}
