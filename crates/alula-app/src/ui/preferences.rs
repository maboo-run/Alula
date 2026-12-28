//! Preferences shared by the workbench and live terminal sessions.
use super::*;
use alula_platform::i18n::tr;

pub(super) const EDITOR_SAMPLE: &str = r#"const Currency = "CNY" // 订单币种
func Total(order Order) int {
    price := order.Price * 2
    if order.Free == true { return 0 }
    return price
}"#;

pub(super) fn editor_sample(key: &str) -> (&'static str, &'static [alula_code::Highlight]) {
    use std::sync::OnceLock;
    type Tokens = OnceLock<Vec<alula_code::Highlight>>;
    static GO: [Tokens; 2] = [const { OnceLock::new() }; 2];
    static HTML: [Tokens; 2] = [const { OnceLock::new() }; 2];
    static RUST: [Tokens; 2] = [const { OnceLock::new() }; 2];
    // Keep every example the same height so the clicked swatch stays put.
    let english = alula_platform::i18n::english();
    let (cache, path, text) = match key {
        "tag" | "attribute" => (
            &HTML,
            "preview.html",
            if english {
                r#"<!-- Order summary -->
<article class="order">
    <h2>Order total</h2>
    <span title="CNY">￥42</span>
    <button>Confirm</button>
</article>"#
            } else {
                r#"<!-- 订单摘要 -->
<article class="order">
    <h2>订单总价</h2>
    <span title="人民币">￥42</span>
    <button>确认</button>
</article>"#
            },
        ),
        "string.escape" | "comment.doc" => (
            &RUST,
            "preview.rs",
            if english {
                r#"/// Build an order summary
fn summary(price: u32) -> String {
    let unit = "CNY";
    let text = "Order total\n";
    format!("{text}{price} {unit}")
}"#
            } else {
                r#"/// 生成订单摘要
fn summary(price: u32) -> String {
    let unit = "CNY";
    let text = "订单总价\n";
    format!("{text}{price} {unit}")
}"#
            },
        ),
        _ => (
            &GO,
            "preview.go",
            if english {
                r#"const Currency = "CNY" // Order currency
func Total(order Order) int {
    price := order.Price * 2
    if order.Free == true { return 0 }
    return price
}"#
            } else {
                EDITOR_SAMPLE
            },
        ),
    };
    (
        text,
        cache[usize::from(english)]
            .get_or_init(|| alula_code::highlight(Path::new(path), text).unwrap_or_default()),
    )
}

#[derive(Clone, Copy)]
pub(super) enum FontTarget {
    Interface,
    Code,
    Document,
    Terminal,
}

impl Workspace {
    pub(super) fn read_git_identity(&mut self, cx: &mut Context<Self>) {
        self.identity_request += 1;
        let request = self.identity_request;
        let generation = self.repo_generation;
        self.git_identity = None;
        let Some(path) = self.root.clone().filter(|_| !self.plain_folder) else {
            return;
        };
        let git = self.git_path();
        cx.spawn(async move |weak, cx| {
            let values = cx
                .background_executor()
                .spawn(async move {
                    let Ok(repo) = Repository::open_with_git(path, git) else {
                        return std::array::from_fn(|_| tr("无法读取仓库").to_owned());
                    };
                    let [author, committer] = repo.user_identities();
                    let base = repo.personal_branch_base().ok().flatten();
                    [
                        author.unwrap_or_else(|| tr("未配置").into()),
                        committer.unwrap_or_else(|| tr("未配置").into()),
                        base.as_deref()
                            .map(branches::short)
                            .unwrap_or(tr("无可用基准"))
                            .into(),
                    ]
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if request == s.identity_request && generation == s.repo_generation {
                    s.git_identity = Some(values);
                    cx.notify()
                }
            });
        })
        .detach();
    }

    pub(super) fn identity_rows(&self, cx: &App) -> AnyElement {
        let Some(values) = &self.git_identity else {
            return div()
                .py_2()
                .text_color(cx.theme().muted_foreground)
                .child(if self.root.is_some() && !self.plain_folder {
                    tr("正在读取…")
                } else {
                    tr("打开仓库后显示作者和提交人")
                })
                .into_any_element();
        };
        div()
            .children(
                [tr("作者"), tr("提交人"), tr("个人提交的比较基准")]
                    .into_iter()
                    .zip(values)
                    .map(|(label, value)| {
                        self.settings_row(
                            label,
                            div().min_w_0().truncate().child(value.clone()),
                            cx,
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn font_picker(&self, target: FontTarget, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        let (id, current) = match target {
            FontTarget::Interface => ("ui-family", &self.settings.ui_font),
            FontTarget::Document => ("document-family", &self.settings.markdown_font),
            FontTarget::Terminal => ("terminal-family", &self.settings.terminal_font),
            FontTarget::Code => ("reader-family", &self.settings.font_family),
        };
        let mono = matches!(target, FontTarget::Code | FontTarget::Terminal);
        let default = if mono {
            tr("系统等宽字体")
        } else {
            tr("系统默认字体")
        };
        Button::new(id)
            .debug_selector(|| id.into())
            .small()
            .label(current.clone().unwrap_or_else(|| default.into()))
            .w(px(220.))
            .icon(IconName::ChevronsUpDown)
            .dropdown_menu(move |mut m, w, _| {
                m = m.scrollable(true).max_h(px(360.));
                let mut fonts = w.text_system().all_font_names();
                fonts.sort();
                fonts.dedup();
                let choices = fonts.into_iter().filter(|name| {
                    if !mono {
                        return true;
                    }
                    let n = name.to_lowercase();
                    [
                        "mono",
                        "code",
                        "menlo",
                        "courier",
                        "consolas",
                        "inconsolata",
                        "hack",
                        "iosevka",
                        "input",
                        "fixed",
                        "nerd font",
                    ]
                    .iter()
                    .any(|part| n.contains(part))
                });
                for name in std::iter::once(None).chain(choices.map(Some)) {
                    let view = view.clone();
                    let label = name.clone().unwrap_or_else(|| default.into());
                    m = m.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = view.update(cx, |s, cx| {
                            match target {
                                FontTarget::Code => s.settings.font_family = name.clone(),
                                FontTarget::Interface => s.settings.ui_font = name.clone(),
                                FontTarget::Terminal => s.settings.terminal_font = name.clone(),
                                FontTarget::Document => s.settings.markdown_font = name.clone(),
                            }
                            s.apply_theme(w, cx);
                            s.save_settings();
                            cx.notify()
                        });
                    }));
                }
                m
            })
            .into_any_element()
    }

    pub(super) fn code_preferences(&self, cx: &mut Context<Self>) -> AnyElement {
        let font = self.font_picker(FontTarget::Code, cx);
        let syntax = &cx.theme().highlight_theme.style.syntax;
        let (sample, spans) = editor_sample(colors::CODE[self.color_item[0]].0);
        let colors = spans
            .iter()
            .filter_map(|h| syntax.style(h.kind).map(|style| (h.range.clone(), style)));
        let preview = StyledText::new(sample).with_highlights(colors);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.settings_row(tr("代码字体"), font, cx))
            .child(
                self.settings_row(
                    tr("基础配色"),
                    div()
                        .flex()
                        .gap_1()
                        .children([tr("经典"), tr("极光")].into_iter().enumerate().map(|(i, label)| {
                            Button::new(("scheme", i))
                                .label(label)
                                .small()
                                .selected((i == 1) == self.settings.vivid_syntax)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.settings.vivid_syntax = i == 1;
                                    s.apply_theme(w, cx);
                                    s.save_settings();
                                    cx.notify()
                                }))
                        })),
                    cx,
                ),
            )
            .child(
                div()
                    .mt_3()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .debug_selector(|| "editor-sample".into())
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(self.settings.font_size))
                    .bg(cx.theme().highlight_theme.style.editor_background.unwrap_or(cx.theme().background))
                    .text_color(cx.theme().highlight_theme.style.editor_foreground.unwrap_or(cx.theme().foreground))
                    .child(preview),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("浅色和深色分别选择方案。单独设置的语言颜色优先于全局，未设置的颜色沿用基础配色。")),
            ).child(self.color_controls(false,cx))
            .into_any_element()
    }

    pub(super) fn terminal_preferences(&self, cx: &mut Context<Self>) -> AnyElement {
        let size = self.settings.terminal_size.clamp(10, 24);

        let font = self.settings.terminal_font.clone().unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "Menlo".into()
            } else {
                "Consolas".into()
            }
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .debug_selector(|| "terminal-sample".into())
                    .font_family(font)
                    .text_size(px(size as f32))
                    .bg(crate::terminal_ui::preview(17, cx))
                    .text_color(crate::terminal_ui::preview(16, cx))
                    .child("alula  main  $ git status --short\n M  service/order.go"),
            )
            .child(self.color_controls(true, cx))
            .into_any_element()
    }

    pub(super) fn diagnostics(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = if self.root.is_none() {
            tr("未打开项目")
        } else if self.plain_folder {
            tr("普通文件夹不建立索引")
        } else if self.index_ready {
            tr("已就绪")
        } else {
            tr("尚未就绪")
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                self.settings_row(
                    tr("本地符号索引"),
                    div().flex().items_center().gap_2().child(state).child(
                        Button::new("refresh-symbols")
                            .small()
                            .label(tr("更新索引"))
                            .disabled(self.root.is_none() || self.index_path.is_none())
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.start_index();
                                s.toast(tr("正在更新符号索引…"), cx);
                                cx.notify()
                            })),
                    ),
                    cx,
                ),
            )
            .child(self.settings_row(tr("项目文件"), self.files.len().to_string(), cx))
            .child(self.settings_row(
                tr("打开的标签"),
                self.reading.tabs.paths().len().to_string(),
                cx,
            ))
            .child(
                div()
                    .mt_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(tr("当前项目的 Git 操作"))
                    .child(
                        Button::new("clear-diagnostics")
                            .small()
                            .ghost()
                            .label(tr("清空记录"))
                            .disabled(self.log.is_empty())
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.log.clear();
                                if matches!(s.feedback, Some(operation_banner::Failure::Git(_))) {
                                    s.feedback = None;
                                }
                                cx.notify()
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("仅在内存中保留最近 100 条，切换项目后清空。")),
            )
            .when(self.log.is_empty(), |d| {
                d.child(div().py_3().child(tr("暂无记录")))
            })
            .children(
                self.log
                    .iter()
                    .rev()
                    .map(|entry| div().py_2().text_sm().child(entry.clone())),
            )
            .into_any_element()
    }
}
