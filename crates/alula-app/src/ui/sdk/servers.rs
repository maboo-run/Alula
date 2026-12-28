//! Selection, detection and command editing share one row per language.
//! Expanding a command must never opt into an LSP or discard a draft.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::{switch::Switch, tooltip::Tooltip};

fn line() -> Div {
    div().flex().items_center().gap_3()
}

fn name_column() -> Div {
    div().w(rems(10.5)).flex_shrink_0().truncate()
}

fn sdk_column(wide: bool) -> Div {
    div()
        .min_w_0()
        .truncate()
        .when(wide, |d| d.w(rems(9.)).flex_shrink_0())
        .when(!wide, |d| d.flex_1())
}

fn state_column() -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .w(rems(5.5))
        .flex_shrink_0()
}

fn switch_column() -> Div {
    div()
        .flex()
        .justify_center()
        .items_center()
        .w(px(40.))
        .flex_shrink_0()
}

fn headings(wide: bool, cx: &App) -> Div {
    line()
        .h(rems(2.25))
        .text_color(cx.theme().muted_foreground)
        .child(name_column().child(tr("语言")))
        .child(
            sdk_column(wide)
                .debug_selector(|| "languages-sdk-heading".into())
                .child("SDK"),
        )
        .when(wide, |d| {
            d.child(div().flex_1().min_w_0().child(tr("服务器命令")))
        })
        .child(state_column().child(tr("服务状态")))
        .child(
            switch_column()
                .debug_selector(|| "languages-lsp-heading".into())
                .child("LSP"),
        )
        .child(div().w(px(24.)))
}

impl Workspace {
    fn lsp_choices(&self) -> Vec<(&str, &str)> {
        let mut entries = lsp::SERVERS
            .iter()
            .map(|&(key, label, _)| (key, label))
            .collect::<Vec<_>>();
        for (id, _) in self.go.extensions.config.descriptions() {
            if !entries.iter().any(|(key, _)| *key == id) {
                entries.push((id, id));
            }
        }
        entries
    }

    fn select_languages(
        &mut self,
        selection: Option<std::collections::BTreeSet<String>>,
        cx: &mut Context<Self>,
    ) {
        if self.settings.lsp_languages != selection {
            self.settings.lsp_languages = selection;
            self.reset_server();
            self.save_settings();
            cx.notify();
        }
    }

    pub(in crate::ui) fn language_selection(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let choices = self.lsp_choices();
        let selected = |key: &str| {
            self.settings
                .lsp_languages
                .as_ref()
                .is_none_or(|ids| ids.contains(key))
        };
        let count = choices.iter().filter(|(key, _)| selected(key)).count();
        let total = choices.len();
        let header = settings::heading(tr("语言配置"), cx)
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(
                div()
                    .debug_selector(move || format!("lsp-count-{count}-{total}"))
                    .child(tf!(
                        "LSP 已选 {count} / {total}",
                        "LSP enabled: {count} / {total}"
                    )),
            )
            .child(div().flex_1())
            .child(
                Button::new("lsp-languages-all")
                    .debug_selector(|| "lsp-languages-all".into())
                    .small()
                    .ghost()
                    .label(tr("全选"))
                    .on_click(cx.listener(|s, _, _, cx| s.select_languages(None, cx))),
            )
            .child(
                Button::new("lsp-languages-none")
                    .debug_selector(|| "lsp-languages-none".into())
                    .small()
                    .ghost()
                    .label(tr("清空"))
                    .on_click(
                        cx.listener(|s, _, _, cx| s.select_languages(Some(Default::default()), cx)),
                    ),
            )
            .child(div().w_px().h_4().bg(cx.theme().border))
            .child(self.recheck_tools(cx));
        let mut card = settings::card(cx).child(headings(wide, cx));
        for (ix, (key, label)) in choices.into_iter().enumerate() {
            let checked = selected(key);
            let switch = self.language_switch(ix, key, checked, cx);
            let entry = if ix < lsp::SERVERS.len() {
                self.server_row(ix, wide, switch, checked, cx)
            } else {
                line()
                    .h(rems(2.625))
                    .child(name_column().child(label.to_owned()))
                    .child(sdk_column(wide).child("—"))
                    .when(wide, |d| {
                        d.child(div().flex_1().truncate().child("languages.json"))
                    })
                    .child(state_column().child(tr("自定义")))
                    .child(switch)
                    .child(div().w(px(24.)))
            };
            card = card.child(entry.border_t_1().border_color(cx.theme().border));
        }
        div().flex().flex_col().child(header).child(card)
    }

    fn language_switch(&self, i: usize, key: &str, checked: bool, cx: &mut Context<Self>) -> Div {
        let selector = format!("lsp-language-{key}");
        let key = key.to_owned();
        switch_column().debug_selector(move || selector).child(
            Switch::new(("lsp-language", i))
                .checked(checked)
                .on_click(cx.listener(move |s, on: &bool, _, cx| {
                    let mut ids = s.settings.lsp_languages.clone().unwrap_or_else(|| {
                        s.lsp_choices()
                            .into_iter()
                            .map(|(id, _)| id.to_owned())
                            .collect()
                    });
                    if *on {
                        ids.insert(key.clone());
                    } else {
                        ids.remove(&key);
                    }
                    s.select_languages(Some(ids), cx)
                })),
        )
    }

    fn toggle_language(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.go.expanded_language = (self.go.expanded_language != Some(i)).then_some(i);
        self.focus.focus(w);
        cx.notify();
    }

    fn sdk_summary(&self, ix: usize, key: &'static str, wide: bool, cx: &App) -> AnyElement {
        let field = installations::fields(key).start;
        let location = self.go.installations.get(&field);
        let label = if self.go.detected.is_none() {
            tr("检测中").to_owned()
        } else if let Some(sdk) = location {
            let name = match key {
                "vue" | "typescript" | "javascript" => "Node.js",
                "java" => "JDK",
                _ => "",
            };
            match &sdk.version {
                Some(version) if !name.is_empty() => format!("{name} {version}"),
                Some(version) => version.clone(),
                None if !name.is_empty() => name.to_owned(),
                None => tr("已识别").to_owned(),
            }
        } else {
            tr("未找到").to_owned()
        };
        sdk_column(wide)
            .id(("sdk-summary", ix))
            .debug_selector(move || format!("sdk-summary-{key}"))
            .text_color(if location.is_some() {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            })
            .child(label)
            .when_some(location, |d, loc| {
                let mut hint = format!("{} · {}", loc.source, loc.path.display());
                if let Some(version) = &loc.version {
                    hint = format!("{version} · {hint}");
                }
                d.tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            })
            .into_any_element()
    }

    fn server_row(
        &self,
        ix: usize,
        wide: bool,
        switch: Div,
        checked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let i = GO.len() + ix;
        let (key, label, default) = lsp::SERVERS[ix];
        let field = &self.go.programs[ix];
        let open = self.go.expanded_language == Some(i);
        let manual = self.settings.lsp_commands.get(key);
        let active = manual.unwrap_or(&field.automatic);
        let draft = self.go.inputs[i].read(cx).value().trim() != active;
        let error = self.tool_error(i, cx);
        let muted = cx.theme().muted_foreground;
        let (state, caption, color) = if error.is_some() {
            ("invalid", tr("输入有误"), cx.theme().danger)
        } else if self.go.detected.is_none() {
            ("detecting", tr("检测中"), muted)
        } else if draft {
            ("draft", tr("待应用"), cx.theme().primary)
        } else if field.problem.is_some() {
            ("unavailable", tr("需配置"), cx.theme().warning)
        } else {
            (
                "available",
                if manual.is_some() {
                    tr("手动指定")
                } else {
                    tr("自动识别")
                },
                cx.theme().success,
            )
        };
        let program = if !field.program.is_empty() {
            &field.program
        } else if manual.is_some() {
            tr("自定义命令")
        } else {
            default.split_whitespace().next().unwrap_or(default)
        };
        let status = state_column()
            .debug_selector(move || format!("lsp-state-{i}"))
            .child(div().size(px(6.)).rounded_full().bg(
                if (checked && self.settings.lsp_enabled) || draft || error.is_some() {
                    color
                } else {
                    muted.opacity(0.5)
                },
            ))
            .child(
                div()
                    .debug_selector(move || format!("lsp-{state}-{key}"))
                    .text_color(muted)
                    .child(caption),
            );
        let toggle = Button::new(("lsp-command", i))
            .debug_selector(move || format!("lsp-command-{i}"))
            .small()
            .ghost()
            .icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .tooltip(format!(
                "{} {label}",
                if open { tr("收起") } else { tr("配置") }
            ))
            .on_click(cx.listener(move |s, _, w, cx| s.toggle_language(i, w, cx)));
        let row = line()
            .h(rems(2.625))
            .child(
                name_column()
                    .id(("language-name", ix))
                    .debug_selector(move || format!("language-name-{key}"))
                    .cursor_pointer()
                    .when(open, |d| {
                        d.font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().primary)
                    })
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| s.toggle_language(i, w, cx))),
            )
            .child(self.sdk_summary(ix, key, wide, cx))
            .when(wide, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(muted)
                        .debug_selector(move || format!("lsp-program-{i}"))
                        .child(program.to_owned()),
                )
            })
            .child(status)
            .child(switch)
            .child(toggle);
        let entry = div()
            .debug_selector(move || format!("lsp-entry-{i}"))
            .flex()
            .flex_col()
            .child(row);
        if !open {
            return entry;
        }
        let detail = error.or_else(|| {
            field
                .problem
                .as_ref()
                .filter(|_| !draft && self.go.detected.is_some())
                .map(|problem| {
                    div()
                        .debug_selector(move || format!("lsp-detail-{i}"))
                        .text_color(cx.theme().warning)
                        .child(problem.clone())
                })
        });
        let mut editor = div().flex().flex_col().gap_2().pt_1().pb_3();
        for field in installations::fields(key) {
            editor = editor
                .child(self.setting_input(field, installations::label(field), cx))
                .children(self.tool_error(field, cx));
        }
        editor = editor
            .child(self.setting_input(i, tr("LSP 命令"), cx))
            .children(detail);
        self.reveal_panel(entry.child(editor), ("expanded-language", i))
    }
}
