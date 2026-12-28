use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use navigation::lsp::{Phase, Report};

const ANALYZING: &str = "正在分析符号…";
const SHOW_AFTER: Duration = Duration::from_millis(180);

// Only a user request owns the picker. Server preload and stale-while-revalidate
// can continue after navigation has finished without covering the result.
pub(super) struct Progress {
    key: RequestKey,
    preview: bool,
    offset: usize,
    pub title: String,
    pub label: String,
    pub rows: usize,
    started: Instant,
    pub seconds: Option<u64>,
}

pub(super) struct Notice {
    pub text: String,
    pub until: Instant,
    preview: bool,
}
pub(super) enum Route {
    Cached,
    Builtin,
    MissingModule(String),
    Server(Arc<Report>),
}

impl Workspace {
    pub(super) fn begin_navigation(
        &mut self,
        title: String,
        label: String,
        offset: usize,
        previous_rows: Option<usize>,
        cx: &App,
    ) {
        self.status = tr(ANALYZING).into();
        self.reading.progress = Some(Progress {
            key: self.session.key(),
            preview: self.secondary_reader(),
            offset,
            title,
            label,
            // A chosen dependency keeps the picker's current bounds and is
            // immediately visible. Fast initial lookups never show a card.
            rows: previous_rows.unwrap_or(3),
            started: cx.background_executor().now(),
            seconds: previous_rows.map(|_| 0),
        });
    }

    pub(super) fn cancel_navigation(&mut self, cx: &mut Context<Self>) -> bool {
        if self.reading.progress.is_none() {
            return false;
        }
        self.reading.jumps.stop_refresh();
        self.reading.invalidate();
        if self.status == tr(ANALYZING) {
            self.status.clear();
        }
        cx.notify();
        true
    }

    pub(super) fn navigation_current(&self, preview: bool, offset: usize, cx: &App) -> bool {
        preview == self.secondary_reader()
            && self.reading.review.as_ref().map_or_else(
                || {
                    (if preview { &self.preview } else { &self.reader })
                        .read(cx)
                        .cursor()
                        == offset
                },
                |snapshot| snapshot.current(self),
            )
    }

    pub(super) fn poll_navigation(
        &mut self,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &self.reading.progress else {
            if self.status == tr(ANALYZING) {
                self.status.clear();
                return true;
            }
            return false;
        };
        if !self.session.accepts(&p.key) || !self.navigation_current(p.preview, p.offset, cx) {
            return self.cancel_navigation(cx);
        }
        let elapsed = now.saturating_duration_since(p.started);
        if elapsed >= SHOW_AFTER && p.seconds != Some(elapsed.as_secs()) {
            if p.seconds.is_none() {
                self.present_candidates(window, cx);
            }
            self.reading.progress.as_mut().unwrap().seconds = Some(elapsed.as_secs());
            return true;
        }
        false
    }

    pub(super) fn toast(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toast(text.into(), false, cx)
    }
    pub(super) fn warn_toast(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toast(text.into(), true, cx)
    }

    // Keep the explanation in the status bar after the unobtrusive warning fades.
    pub(super) fn warn_switch(&mut self, action: &str, cx: &mut Context<Self>) {
        let count = self.tools.drafts.len() + usize::from(self.tools.modified);
        let message = if self.tools.saving {
            tf!(
                "文件正在保存，请稍后再{action}",
                "Saving file. Try again later ({action})"
            )
        } else if self.busy {
            tf!(
                "当前操作尚未完成，请稍后再{action}",
                "Operation in progress. Try again later ({action})"
            )
        } else if self.editing_conflict || self.parked_merge.is_some() {
            tf!(
                "{action}前，请先完成或取消合并编辑",
                "Finish or cancel merge edits first ({action})"
            )
        } else if count > 1 {
            tf!(
                "有 {count} 个文件未保存，请全部保存后再{action}",
                "Save all unsaved files ({count}) first ({action})"
            )
        } else if let Some(path) = self.tools.drafts.keys().next().or(self.selected.as_ref()) {
            tf!(
                "{action}前，请先保存「{}」",
                "Save “{}” first ({action})",
                Self::draft_name(path)
            )
        } else {
            tf!(
                "{action}前，请先保存当前修改",
                "Save your changes first ({action})"
            )
        };
        self.status.clone_from(&message);
        self.warn_toast(message, cx);
    }

    pub(super) fn draft_name(path: &Path) -> String {
        tabs::filename(&path.file_name().unwrap_or_default().to_string_lossy(), 18)
    }

    fn set_toast(&mut self, text: SharedString, warning: bool, cx: &mut Context<Self>) {
        self.reading.notice = None;
        self.toast = Some((
            cx.background_executor().now() + Duration::from_secs(2),
            text,
            warning,
        ));
        cx.notify();
    }

    pub(super) fn show_navigation_notice(
        &mut self,
        text: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status.clear();
        self.toast = None;
        self.reading.notice = Some(Notice {
            text,
            until: cx.background_executor().now() + Duration::from_secs(2),
            preview: self.secondary_reader(),
        });
    }

    pub(super) fn feedback_toast(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        if self.dialog != Dialog::None {
            return None;
        }
        let (label, text, until, warning) = if let Some((until, text, warning)) = &self.toast {
            ("feedback-toast", text.clone(), *until, *warning)
        } else if let Some(n) = &self.reading.notice {
            if n.preview != self.secondary_reader()
                || !matches!(self.overlay, Overlay::None | Overlay::Search)
            {
                return None;
            }
            ("navigation-miss", n.text.clone().into(), n.until, true)
        } else {
            if !self.editing_conflict || self.overlay != Overlay::None {
                return None;
            }
            (
                "merge-complete",
                tr("当前文件的冲突已全部处理，尚未保存").into(),
                self.merge.as_ref()?.complete_until?,
                false,
            )
        };
        let remaining = until.checked_duration_since(cx.background_executor().now())?;
        let alpha = if self.settings.reduced_motion {
            1.
        } else {
            (remaining.as_secs_f32() / 0.2).min(1.)
        };
        Some(
            div()
                .absolute()
                .bottom(px(48.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .debug_selector(move || label.into())
                        .max_w((window.viewport_size().width - px(24.)).clamp(px(1.), px(540.)))
                        .h(px(32.))
                        .px_3()
                        .gap_2()
                        .flex()
                        .items_center()
                        .shadow_md()
                        .rounded_lg()
                        .opacity(alpha)
                        .bg(cx.theme().foreground)
                        .text_color(cx.theme().background)
                        .text_sm()
                        .child(
                            gpui_component::Icon::new(if warning {
                                IconName::TriangleAlert
                            } else {
                                IconName::CircleCheck
                            })
                            .xsmall(),
                        )
                        .child(div().min_w_0().truncate().child(text)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn server_badge(&self, cx: &App) -> Option<AnyElement> {
        let client = self.server.as_ref()?;
        let state = client.report();
        let accepted =
            matches!(&self.reading.route,Some(Route::Server(report)) if Arc::ptr_eq(report,&state));
        let builtin = matches!(self.reading.route, Some(Route::Builtin));
        let selected = if self.secondary_reader() {
            self.reading.preview.as_ref().map(|t| t.source.path())
        } else {
            self.selected.as_deref()
        };
        let current = selected.map(|path| client.language_for(path));
        let disabled = selected.is_some_and(|path| !client.enabled_for(path));
        let same = current == Some(state.language.as_str());
        let missing = match &self.reading.route {
            Some(Route::MissingModule(detail)) if current == Some("go") => Some(detail),
            _ => None,
        };
        let (id, caption) = match state.phase {
            _ if missing.is_some() => ("lsp-missing-module", tr("Go 缺少依赖")),
            _ if disabled && !accepted => ("lsp-builtin", tr("内置导航")),
            Phase::Starting => ("lsp-starting", tr("LSP 启动中")),
            Phase::Querying => ("lsp-querying", tr("LSP 查询中")),
            Phase::Idle => ("lsp-idle", tr("LSP 空闲")),
            _ if builtin => ("lsp-builtin", tr("内置导航")),
            _ if !same && !accepted => ("lsp-waiting", tr("LSP 待命")),
            Phase::Matched if accepted => (
                "lsp-matched",
                if state.language == "go" {
                    tr("Go LSP 命中")
                } else {
                    tr("LSP 命中")
                },
            ),
            Phase::FileLimit(_) => ("lsp-fallback", tr("超出 LSP 单文件上限")),
            Phase::MissingPackage if accepted => ("lsp-missing-module", tr("缺少依赖")),
            Phase::Unavailable(caption) if accepted => ("lsp-fallback", caption),
            Phase::Unavailable(caption) => ("lsp-failed", caption),
            Phase::Empty | Phase::Failed if accepted => ("lsp-fallback", tr("LSP 回退")),
            Phase::Waiting => ("lsp-waiting", tr("LSP 待命")),
            Phase::Failed => ("lsp-failed", tr("LSP 异常")),
            _ => ("lsp-ready", tr("LSP 运行中")),
        };
        let mut detail = state.detail.clone();
        if let Some(module) = missing {
            detail = module.clone();
        } else if id == "lsp-waiting" {
            detail = if current == Some("vue")
                && selected.is_some_and(|p| client.config().language_for(p).is_none())
            {
                tr("Vue 优先使用内置导航，查询依赖时按需启动 TypeScript 服务").into()
            } else if self.settings.lsp_preload
                && selected.is_none_or(|p| client.config().language_for(p).is_none())
            {
                tr("已启用语言服务器，打开支持的源码后自动预加载").into()
            } else {
                tr("已启用语言服务器，首次导航时按需启动").into()
            };
        } else if id == "lsp-builtin" && disabled {
            detail = tr("当前语言未勾选 LSP，使用内置导航").into();
        } else if id == "lsp-builtin" {
            detail = tr("本次跳转由内置导航定位").into();
        }
        let color = match id {
            "lsp-matched" => cx.theme().success,
            "lsp-fallback" | "lsp-failed" | "lsp-missing-module" => cx.theme().warning,
            "lsp-starting" | "lsp-querying" => cx.theme().primary,
            _ => cx.theme().muted_foreground,
        };
        Some(
            div()
                .id("language-server-state")
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .px_1()
                .h(px(21.))
                .rounded_md()
                .hover(|d| d.bg(cx.theme().accent))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(detail.clone()).build(w, cx)
                })
                .child(div().size(px(6.)).rounded_full().bg(color))
                .child(caption)
                .into_any_element(),
        )
    }
}
