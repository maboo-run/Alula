//! One read-only tab per window. Network replies only update its data, never
//! the active project, keyboard focus, settings or the updater's download state.
use super::*;
use updates::github::{Feed, Release};
mod format;
#[cfg(test)]
mod tests;
mod view;

const CACHE_AGE: Duration = Duration::from_secs(10 * 60);
const RETRY_DELAY: Duration = Duration::from_secs(30);

enum Tab {
    Closed,
    Background,
    About,
    Local(FocusHandle),
    Ssh(ssh::SettingsOrigin),
}

#[derive(Default)]
struct Cache {
    feed: Option<Feed>,
    attempted: Option<Instant>,
    loading: bool,
    failed: bool,
}

impl Cache {
    fn begin(&mut self, now: Instant, force: bool) -> bool {
        let lifetime = if self.failed { RETRY_DELAY } else { CACHE_AGE };
        if self.loading
            || (!force
                && self
                    .attempted
                    .is_some_and(|at| now.saturating_duration_since(at) < lifetime))
        {
            return false;
        }
        self.loading = true;
        true
    }
}

pub(super) struct State {
    tab: Tab,
    cache: Cache,
    index: usize,
    sections: Vec<format::Section>,
    versions: ScrollHandle,
    detail: ScrollHandle,
    motion: motion::Motion,
    pub(super) sidebar_hidden: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tab: Tab::Closed,
            cache: Cache::default(),
            index: 0,
            sections: Vec::new(),
            versions: ScrollHandle::new(),
            detail: ScrollHandle::new(),
            motion: motion::Motion::new(true),
            sidebar_hidden: false,
        }
    }
}

impl State {
    pub(super) fn active(&self) -> bool {
        !matches!(self.tab, Tab::Closed | Tab::Background)
    }

    pub(super) fn is_open(&self) -> bool {
        !matches!(self.tab, Tab::Closed)
    }

    fn releases(&self) -> &[Release] {
        self.cache
            .feed
            .as_ref()
            .map_or(&[], |f| f.releases.as_slice())
    }

    pub(super) fn selected(&self) -> Option<&str> {
        self.releases().get(self.index).map(|r| r.version.as_str())
    }

    fn load_detail(&mut self) {
        self.sections = self.releases().get(self.index).map_or_else(Vec::new, |r| {
            format::sections(&r.body, alula_platform::i18n::english())
        });
    }

    fn select(&mut self, index: usize) {
        if index != self.index && index < self.releases().len() {
            self.index = index;
            self.load_detail();
            self.detail.set_offset(Point::default());
            self.versions.scroll_to_item(index);
        }
    }

    fn finish(&mut self, result: anyhow::Result<Feed>, now: Instant) {
        self.cache.loading = false;
        self.cache.attempted = Some(now);
        self.cache.failed = result.is_err();
        let Ok(mut feed) = result else { return };
        let selected = self.selected().map(str::to_owned);
        if feed.recent_only
            && let Some(previous) = self.cache.feed.take()
        {
            feed.retain_older(previous);
        }
        // A refresh can insert several versions before the one being read.
        let index = selected.and_then(|v| feed.releases.iter().position(|r| r.version == v));
        if index.is_none() {
            self.detail.set_offset(Point::default());
        }
        if index != Some(self.index) {
            self.versions.scroll_to_item(index.unwrap_or_default());
        }
        self.index = index.unwrap_or_default();
        self.cache.feed = Some(feed);
        self.load_detail();
    }
}

impl Workspace {
    pub(super) fn open_changelog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_project_tab(w, cx) {
            return;
        }
        if self.changelog.active() {
            self.fetch_changelog(false, cx);
            return;
        }
        if self.overlay == Overlay::Projects {
            self.close_overlay(w, cx);
        }
        self.changelog.tab = if let Some(origin) = self.suspend_ssh(w, cx) {
            Tab::Ssh(origin)
        } else if self.page == Page::Settings {
            Tab::About
        } else {
            Tab::Local(w.focused(cx).unwrap_or_else(|| self.focus.clone()))
        };
        self.clear_symbol_hover(cx);
        w.dismiss_tooltips();
        self.focus.focus(w);
        // The interface language may have changed while this tab was in the background.
        self.changelog.load_detail();
        self.fetch_changelog(false, cx);
        cx.notify();
    }

    pub(super) fn hide_changelog(
        &mut self,
        select_workspace: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.changelog.active() {
            return;
        }
        match std::mem::replace(&mut self.changelog.tab, Tab::Background) {
            Tab::Ssh(origin) => self.resume_ssh(origin, w, cx),
            Tab::Local(focus) => focus.focus(w),
            Tab::About if select_workspace => self.leave_settings(w, cx),
            _ => self.focus.focus(w),
        }
        cx.notify();
    }

    fn close_changelog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.hide_changelog(false, w, cx);
        self.changelog.tab = Tab::Closed;
        cx.notify();
    }

    pub(super) fn settings_from_changelog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.hide_changelog(false, w, cx);
        if self.current_ssh().is_some() {
            self.open_ssh_settings(w, cx);
        } else {
            self.focus.focus(w);
            self.nav(Page::Settings, cx);
        }
    }

    pub(super) fn toggle_changelog_sidebar(&mut self, cx: &mut Context<Self>) {
        self.changelog.sidebar_hidden = !self.changelog.sidebar_hidden;
        cx.notify();
    }

    fn fetch_changelog(&mut self, force: bool, cx: &mut Context<Self>) {
        if !self
            .changelog
            .cache
            .begin(cx.background_executor().now(), force)
        {
            return;
        }
        cx.notify();
        cx.spawn(async move |weak, cx| {
            #[cfg(not(test))]
            let result = updates::network(updates::github::releases()).await;
            #[cfg(test)]
            let result = Ok(tests::feed());
            let _ = weak.update(cx, |s, cx| {
                s.changelog.finish(result, cx.background_executor().now());
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn changelog_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &event.keystroke;
        if self.overlay == Overlay::Projects {
            if k.key != "escape" {
                return;
            }
            self.close_overlay(w, cx);
        } else {
            let binding = crate::shortcuts::capture(k);
            let action = binding
                .as_deref()
                .and_then(|key| self.shortcut_runtime.resolve(key))
                .map(|a| a.id);
            match action {
                Some("close" | "closeFile") => self.close_changelog(w, cx),
                Some("settings") => self.settings_from_changelog(w, cx),
                Some("sidebar") => self.toggle_changelog_sidebar(cx),
                Some("refresh") => self.fetch_changelog(true, cx),
                Some("terminal") => {
                    self.hide_changelog(true, w, cx);
                    self.toggle_terminal(w, cx);
                }
                Some(id @ ("quit" | "fullscreen" | "projects" | "addRepository")) => {
                    self.dispatch_shortcut(id, w, cx);
                }
                None if !k.modifiers.modified() && matches!(k.key.as_str(), "up" | "down") => {
                    let index = self.changelog.index;
                    self.changelog.select(if k.key == "up" {
                        index.saturating_sub(1)
                    } else {
                        index + 1
                    });
                    cx.notify();
                }
                _ => return,
            }
        }
        w.prevent_default();
        cx.stop_propagation();
    }
}
