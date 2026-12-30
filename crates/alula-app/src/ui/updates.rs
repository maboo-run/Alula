//! Application updates belong to the window, independent of project switches.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
pub(super) mod github;
use github::Version;

pub(super) const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Downloading,
    Saved(PathBuf),
    Failed(String),
}

#[derive(Default)]
pub(super) struct State {
    last_check: Option<Instant>,
    phase: Phase,
    available: Option<Version>,
    dismissed: bool,
}

impl State {
    pub(super) fn checking(&self) -> bool {
        matches!(self.phase, Phase::Checking)
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading)
    }

    fn due(&self, now: Instant) -> bool {
        !self.busy()
            && self
                .last_check
                .is_none_or(|at| now.saturating_duration_since(at) >= INTERVAL)
    }
}

pub(super) async fn network<T: Send + 'static>(
    job: impl Future<Output = anyhow::Result<T>> + Send + 'static,
) -> anyhow::Result<T> {
    HTTP_RUNTIME
        .as_ref()
        .map_err(|_| anyhow::anyhow!(tr("无法启动更新服务")))?
        .spawn(job)
        .await
        .map_err(|_| anyhow::anyhow!(tr("更新服务异常")))?
}

impl Workspace {
    pub(super) fn poll_updates(&mut self, cx: &mut Context<Self>) {
        if self.settings.auto_check_updates && self.updates.due(cx.background_executor().now()) {
            self.check_updates(true, cx);
        }
    }

    pub(super) fn check_updates(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if self.updates.busy() {
            return;
        }
        self.updates.last_check = Some(cx.background_executor().now());
        let previous = std::mem::replace(&mut self.updates.phase, Phase::Checking);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            #[cfg(not(test))]
            let result = network(github::check()).await;
            // Virtual windows never contact GitHub.
            #[cfg(test)]
            let result = Version::parse("99.0.0").map(Some);
            let _ = weak.update(cx, |s, cx| {
                let updates = &mut s.updates;
                updates.phase = match result {
                    _ if automatic && !s.settings.auto_check_updates => previous,
                    Ok(Some(v)) if updates.available == Some(v) => {
                        if !automatic {
                            updates.dismissed = false;
                        }
                        // A successful retry clears earlier errors without losing
                        // the link to an already verified download.
                        match previous {
                            Phase::Saved(path) => Phase::Saved(path),
                            _ => Phase::Idle,
                        }
                    }
                    Ok(version) => {
                        updates.available = version;
                        updates.dismissed = false;
                        if version.is_some() {
                            Phase::Idle
                        } else {
                            Phase::Current
                        }
                    }
                    Err(_) if automatic => previous,
                    Err(e) => Phase::Failed(e.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let Some(v) = self.updates.available else {
            return;
        };
        let Some(name) = v.filename() else { return };
        if self.updates.busy() {
            return;
        }
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let dir = home.join("Downloads");
        let picker = cx.prompt_for_new_path(if dir.is_dir() { &dir } else { &home }, Some(&name));
        self.updates.phase = Phase::Downloading;
        self.updates.dismissed = false;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let phase = match picker.await {
                Ok(Ok(Some(path))) => {
                    let result = network(async move {
                        github::download(v, &path).await?;
                        Ok(path)
                    })
                    .await;
                    match result {
                        Ok(path) => Phase::Saved(path),
                        Err(e) => Phase::Failed(e.to_string()),
                    }
                }
                Ok(Err(e)) => Phase::Failed(e.to_string()),
                _ => Phase::Idle,
            };
            let _ = weak.update(cx, |s, cx| {
                s.updates.phase = phase;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn update_notice(&self, about: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = &self.updates;
        if !about && (state.dismissed || state.available.is_none()) {
            return None;
        }
        let Some(v) = state.available else {
            let text = match &state.phase {
                Phase::Current => tr("已是最新版本"),
                Phase::Failed(e) => e.as_str(),
                _ => return None,
            };
            return Some(
                div()
                    .debug_selector(|| "update-notice".into())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text.to_owned())
                    .into_any_element(),
            );
        };
        let label = match &state.phase {
            Phase::Downloading => tf!(
                "正在下载并校验 Alula {v}…",
                "Downloading and verifying Alula {v}…"
            ),
            Phase::Saved(_) => tf!(
                "Alula {v} 已下载，SHA-256 校验通过",
                "Alula {v} downloaded and verified with SHA-256"
            ),
            Phase::Failed(e) => e.clone(),
            _ => tf!("发现新版本 Alula {v}", "Alula {v} is available"),
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                text_button("release-page")
                    .debug_selector(|| "release-page".into())
                    .ghost()
                    .label(tr("发布说明"))
                    .on_click(move |_, _, cx| cx.open_url(&v.page())),
            )
            .when_some(v.filename(), |d, name| {
                if let Phase::Saved(path) = &state.phase {
                    let path = path.clone();
                    d.child(
                        text_button("show-update")
                            .label(tr("显示文件"))
                            .tooltip(path.display().to_string())
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Err(e) = alula_platform::reveal_in_file_manager(&path) {
                                    s.updates.phase = Phase::Failed(e.to_string());
                                    cx.notify();
                                }
                            })),
                    )
                } else {
                    d.child(
                        text_button("download-update")
                            .debug_selector(|| "download-update".into())
                            .primary()
                            .label(tr("下载更新"))
                            .tooltip(name)
                            .disabled(state.busy())
                            .on_click(cx.listener(|s, _, _, cx| s.download_update(cx))),
                    )
                }
            });
        if about {
            return Some(
                div()
                    .debug_selector(|| "update-notice".into())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(label)
                    .child(actions)
                    .into_any_element(),
            );
        }
        Some(
            operation_banner::banner("update-notice", cx.theme().primary, label)
                .child(actions)
                .child(
                    Button::new("dismiss-update")
                        .debug_selector(|| "dismiss-update".into())
                        .small()
                        .ghost()
                        .icon(IconName::Close)
                        .tooltip(tr("稍后再说"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.updates.dismissed = true;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, INTERVAL, Instant, Phase, State};

    #[test]
    fn updates_wait_a_day_and_never_interrupt_a_download() {
        let now = Instant::now();
        let mut s = State::default();
        assert!(s.due(now));
        s.last_check = Some(now);
        assert!(!s.due(now + INTERVAL - Duration::from_secs(1)));
        assert!(s.due(now + INTERVAL));
        for phase in [Phase::Checking, Phase::Downloading] {
            s.phase = phase;
            assert!(!s.due(now + INTERVAL));
        }
    }
}
