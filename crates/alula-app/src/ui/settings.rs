use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
mod catalog;
pub(super) use catalog::Section;
use catalog::{Control, Group, Item};
use gpui_component::{Icon, switch::Switch};

// Both settings search fields use the same case-insensitive, all-terms rule.
// Fold the query once at the input, and let each term match a different field.
pub(super) fn matches_query(query: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

pub(super) fn card(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded_xl()
        .bg(cx.theme().sidebar.opacity(0.75))
        .px_4()
}
pub(super) fn heading(label: impl IntoElement, cx: &App) -> Div {
    div()
        .mt_4()
        .mb_2()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(label)
}
fn settings_column() -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .w_full()
        .max_w(px(940.))
        .mx_auto()
        .px_5()
}

impl Workspace {
    pub(super) fn settings_row(
        &self,
        title: &str,
        control: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(title.to_owned())
            .child(control)
            .into_any_element()
    }

    pub(super) fn preference_changed(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(id, "terminal-appearance" | "theme") {
            self.clear_color_input(w, cx);
        }
        match id {
            "ui-language" => {
                gpui_component::set_locale(self.settings.ui_language.apply());
                self.refresh_placeholders(w, cx);
                self.refresh_tool_placeholders(w, cx);
                self.save_settings();
                crate::install_menus(&self.shortcut_runtime, cx);
                cx.refresh_windows();
                return;
            }
            "file-case-sensitive" => self.matches.invalidate(),
            "search-clear-minutes" => {
                self.expire_search_query(cx.background_executor().now(), w, cx)
            }
            "lsp-enabled" | "lsp-timeout" | "lsp-preload" | "lsp-file" => self.reset_server(),
            "scan-file" => {
                self.clear_search();
                self.start_text_index();
                self.recent_search = None;
                self.clear_navigation_caches();
                self.index_ready = false;
                self.start_index();
            }
            "lsp-memory" => {
                self.reset_server();
                self.detect_tools(cx);
            }
            "terminal-size" | "terminal-appearance" => {
                crate::terminal_ui::configure(&self.settings, cx)
            }
            "terminal-right-setting" => self.terminal.maximized = false,
            "theme" | "accent" | "ui-size" | "code-size" => self.apply_theme(w, cx),
            "restore-reading" if !self.settings.restore_reading => {
                self.settings.workspace.clear();
                self.settings.active_project = None;
            }
            "recent-limit" => self
                .settings
                .recent_projects
                .truncate(self.settings.recent_limit),
            "auto-save" => self.tools.last_edit = None,
            "preview-on-click" if !self.settings.preview_on_click => {
                self.reading.tabs.keep_preview()
            }
            "compact-folders" => self.rebuild_tree(cx),
            "tree-sort" | "tree-details" => {
                self.refresh_tree_info(cx);
                self.rebuild_tree(cx)
            }
            "tab-placement" => {
                self.tab_move = None;
                self.file_tabs_scroll = ScrollHandle::new();
                self.reading.tab_layout.set(None);
            }
            "tab-limit" => {
                if let Some(path) = self.session.current() {
                    self.trim_tabs(&path)
                }
            }
            "numbers" => {
                // Only the merge editor still owns its native line numbers.
                self.editor.update(cx, |i, cx| {
                    i.set_line_number(!self.settings.hide_line_numbers, w, cx)
                });
            }
            "markdown-remote-images" => {
                // Discard resolved inline/figure slots along with pending parses.
                self.tools.live_task = None;
                self.tools.live = None;
            }
            "markdown-numbered" | "markdown-breaks" => self.reformat_markdown(cx),
            "branch-tint" => self.load_personal_blame(cx),
            "git-all" => {
                self.timeline.branch = (!self.settings.git_all_branches).then(|| "HEAD".to_owned());
                self.timeline.scope = None;
                self.history_preferences_changed = true;
            }
            "unified-setting" => {
                self.set_unified(self.settings.unified_diff, w, cx);
                return;
            }
            "ignore-whitespace" => {
                self.set_whitespace(self.settings.ignore_whitespace, cx);
                return;
            }
            "refresh-seconds" => self.last_refresh = Instant::now(),
            "auto-fetch" | "fetch-minutes" => {
                self.stop_remote_check();
                self.last_fetch = Instant::now();
            }
            _ => {}
        }
        self.save_settings();
        cx.notify();
    }

    pub(super) fn finish_number(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.number_setting.take() else {
            return;
        };
        cx.notify();
        let Ok(value) = self.number_field.read(cx).value().trim().parse::<usize>() else {
            return;
        };
        for Group(_, _, items) in catalog::groups(&self.settings) {
            for Item(key, _, _, control) in items {
                if key == id
                    && let Control::Step(old, min, max, _, _, set) = control
                {
                    let n = value.clamp(min, max);
                    if n != old {
                        set(&mut self.settings, n);
                        self.preference_changed(id, w, cx);
                    }
                    return;
                }
            }
        }
    }

    fn preference_row(
        label: &'static str,
        description: Option<&'static str>,
        control: impl IntoElement,
        cx: &App,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py_2p5()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(label))
                    .when_some(description, |d, text| {
                        d.child(
                            div()
                                .mt_1()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(text),
                        )
                    }),
            )
            .child(div().flex_shrink_0().child(control))
    }

    fn item_control(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let Item(id, _, description, control) = *item;
        let change = move |set: catalog::Set, value: usize| {
            move |s: &mut Self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
                set(&mut s.settings, value);
                s.preference_changed(id, w, cx);
            }
        };
        match control {
            Control::Toggle(checked, set) => div()
                .debug_selector(|| id.into())
                .child(
                    Switch::new(id)
                        .checked(checked)
                        .when(matches!(id, "lsp-enabled" | "numbers" | "minimap"), |s| {
                            s.tooltip(description)
                        })
                        .disabled(id == "reduce-motion" && alula_platform::prefers_reduced_motion())
                        .on_click(cx.listener(move |s, v: &bool, w, cx| {
                            set(&mut s.settings, usize::from(*v));
                            s.preference_changed(id, w, cx)
                        })),
                )
                .into_any_element(),
            Control::Choice(value, labels, set) => div()
                .flex()
                .items_center()
                .gap_1()
                .when(id == "markdown-leading" && value == usize::MAX, |d| {
                    d.child(format!("{}%", self.settings.markdown_leading))
                })
                .when(id == "markdown-width" && value == usize::MAX, |d| {
                    d.child(format!("{} em", self.settings.markdown_measure))
                })
                .children(labels.iter().enumerate().map(|(i, &label)| {
                    text_button((id, i))
                        .debug_selector(|| format!("{id}-{i}"))
                        .label(tr(label))
                        .selected(i == value)
                        .on_click(cx.listener(change(set, i)))
                }))
                .when(id == "accent", |d| {
                    d.child(self.palette_button(cx.theme().primary.to_rgb(), true, cx))
                })
                .into_any_element(),
            Control::Step(value, min, max, increment, unit, set) => {
                let n = value.clamp(min, max);
                let zero = if matches!(id, "refresh-seconds" | "search-clear-minutes") {
                    tr("已关闭")
                } else {
                    tr("不限制")
                };
                let step = |add: bool, cx: &mut Context<Self>| {
                    Button::new((id, usize::from(add)))
                        .debug_selector(|| format!("{id}-{}", if add { "plus" } else { "minus" }))
                        .icon(if add { IconName::Plus } else { IconName::Minus })
                        .small()
                        .ghost()
                        .disabled(if add { n == max } else { n == min })
                        .on_click(cx.listener(change(
                            set,
                            if add {
                                (n + increment).min(max)
                            } else {
                                n.saturating_sub(increment).max(min)
                            },
                        )))
                };
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(step(false, cx))
                    .child(if self.number_setting == Some(id) {
                        div()
                            .w(px(80.))
                            .when(id.starts_with("lsp-"), |d| d.w(rems(6.5)))
                            .child(Input::new(&self.number_field).small())
                            .into_any_element()
                    } else {
                        text_button(id)
                            .ghost()
                            .min_w(px(68.))
                            .when(id.starts_with("lsp-"), |b| b.w(rems(6.5)))
                            .debug_selector(|| format!("{id}-number"))
                            .tooltip(if min == 0 {
                                tf!(
                                    "输入 {min}–{max}，0 表示{zero}",
                                    "Enter {min}–{max}, 0 for {zero}"
                                )
                            } else {
                                tf!("输入 {min}–{max}", "Enter {min}–{max}")
                            })
                            .label(if n == 0 {
                                zero.to_owned()
                            } else {
                                format!("{n}{unit}")
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.finish_number(w, cx);
                                s.number_setting = Some(id);
                                s.number_field.update(cx, |r, cx| {
                                    r.set_placeholder(n.to_string(), w, cx);
                                    r.set_value("", w, cx);
                                    r.focus(w, cx)
                                });
                                cx.notify()
                            }))
                            .into_any_element()
                    })
                    .child(step(true, cx))
                    .into_any_element()
            }
            Control::MarkdownTheme => self.markdown_themes(cx),
            Control::Font(target) => self.font_picker(target, cx),
            Control::ClearRecent => text_button(id)
                .debug_selector(|| id.into())
                .label(tf!(
                    "清空 ({})",
                    "Clear ({})",
                    self.settings.recent_projects.len()
                ))
                .disabled(self.settings.recent_projects.is_empty())
                .on_click(cx.listener(|s, _, _, cx| {
                    s.settings.recent_projects.clear();
                    s.record_on_open = false;
                    s.save_settings();
                    cx.notify()
                }))
                .into_any_element(),
            Control::ShowConfig => text_button(id)
                .label(tr("显示设置文件"))
                .icon(IconName::ExternalLink)
                .disabled(self.settings_store.is_none())
                .on_click(cx.listener(|s, _, _, cx| {
                    s.save_settings();
                    if let Some(store) = &s.settings_store
                        && let Err(e) = alula_platform::reveal_in_file_manager(store.path())
                    {
                        s.warn_toast(e.to_string(), cx);
                    }
                    cx.notify()
                }))
                .into_any_element(),
        }
    }

    fn about_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let github = text_button("about-github")
            .debug_selector(|| "about-github".into())
            .link()
            .px_0()
            .label("maboorun/alula")
            .tooltip(tr("在浏览器中打开 GitHub 仓库"))
            .on_click(|_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY")));
        let changelog = text_button("about-changelog")
            .debug_selector(|| "about-changelog".into())
            .link()
            .px_0()
            .label(tr("查看"))
            .tooltip(tr("在新标签页中查看更新日志"))
            .on_click(cx.listener(|s, _, w, cx| s.open_changelog(w, cx)));
        let version = text_button("copy-build")
            .debug_selector(|| "copy-build".into())
            .ghost()
            .label(format!("{}{}", tr("版本 "), env!("CARGO_PKG_VERSION")))
            .tooltip(tr("复制版本信息"))
            .on_click(cx.listener(|s, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    concat!("Alula ", env!("CARGO_PKG_VERSION")).into(),
                ));
                s.toast(tr("已复制版本信息"), cx);
                cx.notify();
            }));
        let check = text_button("check-updates")
            .debug_selector(|| "check-updates".into())
            .label(if self.updates.checking() {
                tr("正在检查…")
            } else {
                tr("检查更新")
            })
            .disabled(self.updates.busy())
            .on_click(cx.listener(|s, _, _, cx| s.check_updates(false, cx)));
        let automatic = div().debug_selector(|| "auto-check-updates".into()).child(
            Switch::new("auto-check-updates")
                .checked(self.settings.auto_check_updates)
                .on_click(cx.listener(|s, enabled: &bool, _, cx| {
                    s.settings.auto_check_updates = *enabled;
                    s.save_settings();
                    s.poll_updates(cx);
                    cx.notify();
                })),
        );
        div()
            .debug_selector(|| "about-product".into())
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .py_3()
            .child(self.about_logo())
            .child(div().text_xl().font_weight(FontWeight::BOLD).child("Alula"))
            .child(version)
            .child(check)
            .children(self.update_notice(true, cx))
            .child(
                card(cx)
                    .debug_selector(|| "about-details".into())
                    .mt_4()
                    .w(px(480.))
                    .max_w_full()
                    .flex_shrink_0()
                    .whitespace_normal()
                    .child(Self::preference_row(
                        tr("自动检查更新"),
                        Some(tr("启动时及每隔 24 小时检查 GitHub 正式版，下载前会询问你")),
                        automatic,
                        cx,
                    ))
                    .child(
                        Self::preference_row("Github", None, github, cx)
                            .py_2()
                            .border_t_1()
                            .border_color(cx.theme().border),
                    )
                    .child(
                        Self::preference_row(tr("更新日志"), None, changelog, cx)
                            .py_2()
                            .border_t_1()
                            .border_color(cx.theme().border),
                    )
                    .child(
                        div()
                            .debug_selector(|| "about-license".into())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .py_3()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(tr("开源许可"))
                            .child(env!("CARGO_PKG_LICENSE")),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn choose_section(&mut self, page: Section, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_number(w, cx);
        self.theme_cursor = None;
        if self.settings_section != page {
            self.clear_color_input(w, cx);
        }
        self.settings_query
            .update(cx, |i, cx| i.set_value("", w, cx));
        self.focus.focus(w);
        if page == Section::About {
            self.about_started = cx.background_executor().now();
        }
        self.settings_section = page;
        if page == Section::Languages {
            self.detect_tools(cx);
        }
        if page == Section::Git {
            self.read_git_identity(cx);
        }
        cx.notify();
    }

    pub(super) fn settings_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.settings_section;
        let query = self.settings_query.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();
        let matches = |text: &str| matches_query(&query, text);
        let sidebar_width = px(212. * self.motion.fraction);
        let mut content = settings_column()
            // Resolve wrapped dependency messages at the actual column width
            // before computing the height of the scrollable content.
            .when(page == Section::Languages, |d| {
                d.w((window.viewport_size().width - sidebar_width).min(px(940.)))
            })
            .debug_selector(|| "settings-column".into())
            .flex_col()
            .pb_5();
        let mut found = false;
        for Group(section, title, items) in catalog::groups(&self.settings) {
            if !searching && section != page {
                continue;
            }
            let group = if searching {
                format!("{}  /  {title}", section.meta().1)
            } else {
                title.into()
            };
            let languages = section == Section::Languages && !searching;
            let advanced = languages && title == tr(catalog::ADVANCED);
            let mut group_card = if advanced {
                div().flex().flex_col()
            } else {
                card(cx)
            };
            let mut first = true;
            for item in items {
                let Item(id, label, description, control) = item;
                if id == "fetch-minutes" && self.settings.periodic_fetch_minutes == 0 {
                    continue;
                }
                if searching {
                    let choices = match control {
                        Control::Choice(_, labels, _) => {
                            labels.iter().copied().map(tr).collect::<Vec<_>>().join(" ")
                        }
                        _ => String::new(),
                    };
                    let aliases = if id == "ui-language" {
                        "界面语言 跟随系统 language locale system"
                    } else {
                        ""
                    };
                    if !matches(&format!(
                        "{group} {label} {description} {id} {choices} {aliases}"
                    )) {
                        continue;
                    }
                }
                // Keep LSP help searchable without adding a second line to
                // the settings page or the same controls in search results.
                let description = (section != Section::Languages
                    && !matches!(id, "numbers" | "minimap"))
                .then_some(description);
                group_card = group_card.child(
                    Self::preference_row(label, description, self.item_control(&item, cx), cx)
                        .when(section == Section::Editor, |d| d.py_2())
                        .when(!first, |d| d.border_t_1().border_color(cx.theme().border)),
                );
                first = false;
            }
            if !first {
                found = true;
                if advanced {
                    content = content.child(self.advanced_settings(group_card, cx));
                } else {
                    content = content.child(heading(group, cx)).child(group_card);
                    if languages {
                        let width = (window.viewport_size().width - sidebar_width).min(px(940.));
                        content = content
                            .child(self.language_selection(width >= window.rem_size() * 49., cx));
                    }
                }
            }
        }
        for (section, keywords) in [
            (
                Section::Languages,
                tr(
                    "语言与工具链 SDK 语言服务器 LSP 自定义 扩展 配置 languages.json Go GOROOT GOPATH GOMODCACHE 工作区 模块缓存 依赖 gopls Python 虚拟环境 Pyright Java JDK jdtls PHP Intelephense C Clang GCC Rust rust-analyzer Node.js Vue JavaScript TypeScript JS TS JSX TSX 命令 参数 检测 勾选 选择 启用",
                ),
            ),
            (
                Section::Editor,
                tr("编辑器 代码字体 语法配色方案 颜色 变量 常量 导入 JetBrains"),
            ),
            (
                Section::Terminal,
                tr("终端 配色方案 颜色 预览 ANSI 导入 JetBrains"),
            ),
            (Section::Git, tr("Git 身份 作者 提交人 可执行文件 路径")),
            (Section::Keys, tr("快捷键 录制 重置")),
            (Section::Logs, tr("日志 诊断 符号索引")),
            (
                Section::About,
                tr(
                    "关于 版本历史 更新日志 GitHub maboorun/alula 项目仓库 开源许可 MIT 检查更新 启动时自动检查更新",
                ),
            ),
        ] {
            if searching && matches(keywords) {
                found = true;
                content = content.child(
                    action_button(("find-page", section as usize))
                        .debug_selector(|| format!("find-{}", section.meta().0))
                        .mt_3()
                        .label(if section == Section::About {
                            tr("关于  ›  版本、检查更新、更新日志、GitHub 与开源许可").to_owned()
                        } else if section == Section::Languages {
                            tr("语言与工具链  ›  SDK 与语言服务器").to_owned()
                        } else {
                            format!("{}  ›  {keywords}", section.meta().1)
                        })
                        .on_click(cx.listener(move |s, _, w, cx| s.choose_section(section, w, cx))),
                );
            } else if !searching && section == page {
                let extra = match page {
                    Section::Languages => self.custom_languages(cx).into_any_element(),
                    Section::Editor => self.code_preferences(cx),
                    Section::Terminal => self.terminal_preferences(cx),
                    Section::Git => self.git_preferences(cx),
                    Section::Keys => self.shortcut_settings(cx),
                    Section::Logs => self.diagnostics(cx),
                    Section::About => self.about_view(cx),
                    _ => unreachable!(),
                };
                // Keep custom sections stretched to the same column as catalog rows.
                if matches!(page, Section::Editor | Section::Terminal) {
                    content = content
                        .child(heading(tr("配色与预览"), cx))
                        .child(card(cx).py_3().child(extra));
                } else if page == Section::Languages {
                    content = content.child(extra);
                } else {
                    content = content.child(div().mt_4().flex().flex_col().child(extra));
                }
            }
        }
        // Global results use the actual binding controls, independently of
        // any "changed only" filter or query left on the shortcuts page.
        if searching
            && !matches(tr("快捷键"))
            && let Some(rows) = self.shortcut_rows(&query, false, cx)
        {
            found = true;
            content = content
                .child(heading(tr("快捷键"), cx))
                .child(card(cx).pb_2().child(rows));
        }
        if searching && !found {
            content = content.child(
                heading(tr("没有匹配的设置，试试「标签」或「字号」"), cx)
                    .debug_selector(|| "settings-empty".into()),
            );
        }
        let sidebar = div()
            .w(sidebar_width)
            .opacity(self.motion.fraction)
            .overflow_hidden()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .when(self.motion.fraction > 0., |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .p_3()
                        .gap_3()
                        .child(
                            div().debug_selector(|| "settings-query".into()).child(
                                Input::new(&self.settings_query)
                                    .prefix(Icon::new(IconName::Search).small())
                                    .cleanable(true),
                            ),
                        )
                        .child(
                            div()
                                .id("settings-nav")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .children(Section::ALL.map(|section| {
                                    let (id, label, icon) = section.meta();
                                    div()
                                        .id(id)
                                        .debug_selector(|| format!("settings-{id}"))
                                        .pl_2()
                                        .pr_1()
                                        .h(px(36.))
                                        .mb_1()
                                        .rounded_md()
                                        .flex()
                                        .text_sm()
                                        .gap_2()
                                        .items_center()
                                        .cursor_pointer()
                                        .when(!searching && page == section, |d| {
                                            d.bg(cx.theme().accent)
                                                .font_weight(FontWeight::SEMIBOLD)
                                        })
                                        .hover(|d| d.bg(cx.theme().accent))
                                        .child(Icon::new(icon).small())
                                        .child(div().min_w_0().truncate().child(label))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.choose_section(section, w, cx)
                                        }))
                                })),
                        ),
                )
            });
        div()
            .flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(rems(0.94))
            .child(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                settings_column()
                                    .debug_selector(|| "settings-heading".into())
                                    .items_center()
                                    .gap_2()
                                    .py_3()
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr("设置")),
                                    )
                                    .child(Icon::new(IconName::ChevronRight).small())
                                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(
                                        if searching {
                                            tr("搜索结果")
                                        } else {
                                            page.meta().1
                                        },
                                    ))
                                    .child(
                                        text_button("back-workspace")
                                            .debug_selector(|| "back-workspace".into())
                                            .label(tr("返回工作台"))
                                            .on_click(cx.listener(|s, _, w, cx| {
                                                s.settings_query
                                                    .update(cx, |i, cx| i.set_value("", w, cx));
                                                s.leave_settings(w, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "settings-content-{}-{query}",
                                page.meta().0
                            )))
                            .debug_selector(|| "settings-content".into())
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(page == Section::Languages && !searching, |d| {
                                d.track_scroll(&self.go.language_scroll)
                            })
                            .child(content),
                    )
                    .when_some(self.settings_save_error.as_ref(), |d, error| {
                        d.child(
                            settings_column()
                                .debug_selector(|| "settings-save-error".into())
                                .py_2()
                                .text_color(cx.theme().danger)
                                .child(error.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
    fn git_preferences(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .child(
                div()
                    .mt_3()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("当前仓库的 Git 身份")),
            )
            .child(self.identity_rows(cx))
            .child(
                div()
                    .mt_3()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Git 可执行文件")),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.settings_git)))
                    .child(
                        text_button("save-git")
                            .label(tr("保存"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| {
                                let value = s.settings_git.read(cx).value().trim().to_owned();
                                let path = PathBuf::from(&value);
                                if !value.is_empty() && !alula_platform::is_executable(&path) {
                                    s.warn_toast(tr("请选择可执行文件的绝对路径"), cx);
                                } else {
                                    s.settings.git_executable =
                                        if value.is_empty() { None } else { Some(path) };
                                    s.save_settings();
                                    s.read_git_identity(cx);
                                    s.refresh(cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("留空则自动查找系统 Git。")),
            )
            .into_any_element()
    }
}
