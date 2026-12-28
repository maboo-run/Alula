//! Per-appearance editor and terminal colors. Import data only, never external resources.
use alula_platform::i18n::tr;
use alula_platform::tf;
mod schemes;
use super::*;
use crate::terminal_ui;
mod picker;
pub(super) use picker::Palette;
pub(super) use schemes::{SchemeDraft, Scope};
use std::collections::BTreeMap;

const INVALID_HEX: &str = "请输入六位十六进制颜色，如 #006296";

pub(super) type Colors = BTreeMap<String, u32>;

// Parent styles precede their more specific overrides in both the UI and apply().
pub(super) const CODE: &[(&str, &str, &str)] = &[
    ("keyword", "关键字", "DEFAULT_KEYWORD"),
    ("string", "字符串", "DEFAULT_STRING"),
    ("comment", "注释", "DEFAULT_LINE_COMMENT"),
    ("number", "数字", "DEFAULT_NUMBER"),
    ("type", "类型", "DEFAULT_CLASS_NAME"),
    ("function", "函数", "DEFAULT_FUNCTION_DECLARATION"),
    ("property", "字段", "DEFAULT_INSTANCE_FIELD"),
    ("variable", "变量", "DEFAULT_LOCAL_VARIABLE"),
    ("constant", "常量", "DEFAULT_CONSTANT"),
    ("foreground", "正文", "TEXT"),
    ("background", "背景", "TEXT"),
    ("boolean", "布尔值", "DEFAULT_BOOLEAN"),
    ("operator", "运算符", "DEFAULT_OPERATION_SIGN"),
    ("punctuation", "标点", "DEFAULT_COMMA"),
    ("punctuation.bracket", "括号", "DEFAULT_PARENTHS"),
    ("string.escape", "转义字符", "DEFAULT_VALID_STRING_ESCAPE"),
    ("variable.special", "参数", "DEFAULT_PARAMETER"),
    ("tag", "标签", "HTML_TAG_NAME"),
    ("attribute", "属性", "HTML_ATTRIBUTE_NAME"),
    ("comment.doc", "文档注释", "DEFAULT_DOC_COMMENT"),
];
const ANSI: [&str; 16] = [
    "BLACK",
    "RED",
    "GREEN",
    "YELLOW",
    "BLUE",
    "MAGENTA",
    "CYAN",
    "GRAY",
    "DARKGRAY",
    "RED_BRIGHT",
    "GREEN_BRIGHT",
    "YELLOW_BRIGHT",
    "BLUE_BRIGHT",
    "MAGENTA_BRIGHT",
    "CYAN_BRIGHT",
    "WHITE",
];
fn scope_key(name: &str, light: bool) -> String {
    let name = if name == "markdown" {
        "code-markdown"
    } else {
        name
    };
    format!("{name}-{}", if light { "light" } else { "dark" })
}
// GPUI's packed integer conversion truncates channels after the HSL round trip.
fn hex_value(c: Rgba) -> u32 {
    [c.r, c.g, c.b].into_iter().fold(0, |value, channel| {
        (value << 8) | (channel * 255.).round() as u32
    })
}
fn parse_hex(value: &str) -> Option<u32> {
    let s = value.trim().trim_start_matches('#');
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}
fn read_scheme(xml: &str, terminal: bool) -> anyhow::Result<(Option<String>, Colors)> {
    anyhow::ensure!(xml.len() <= 4 * 1024 * 1024, tr("配色文件不能超过 4 MB"));
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    anyhow::ensure!(
        root.has_tag_name("scheme"),
        tr("请选择 JetBrains .icls 配色文件")
    );
    let options = root
        .children()
        .find(|e| e.has_tag_name("attributes"))
        .into_iter()
        .flat_map(|e| e.children())
        .filter_map(|e| Some((e.attribute("name")?, e)))
        .collect::<BTreeMap<_, _>>();
    let attribute = |name: &str, field: &str| {
        let mut node = options.get(name)?;
        for _ in 0..32 {
            if let Some(value) = node
                .descendants()
                .find(|e| e.attribute("name") == Some(field))
                .and_then(|e| e.attribute("value"))
            {
                return Some(value);
            }
            node = options.get(node.attribute("baseAttributes")?)?;
        }
        None
    };
    let mut colors = Colors::new();
    let mut add = |key: &str, value: &str| -> anyhow::Result<()> {
        let c = parse_hex(value)
            .ok_or_else(|| anyhow::anyhow!(tf!("无效的配色值 · {key}", "Invalid color · {key}")))?;
        colors.insert(key.into(), c);
        Ok(())
    };
    for &(key, _, name) in CODE {
        if terminal && !matches!(key, "background" | "foreground") {
            continue;
        }
        let field = if key == "background" {
            "BACKGROUND"
        } else {
            "FOREGROUND"
        };
        if let Some(v) =
            attribute(name, field).or_else(|| match key {
                "function" => attribute("DEFAULT_FUNCTION_CALL", field),
                "comment" => attribute("DEFAULT_BLOCK_COMMENT", field),
                "type" => attribute("DEFAULT_INTERFACE_NAME", field),
                "constant" => attribute("DEFAULT_STATIC_FINAL_FIELD", field),
                "punctuation" => attribute("DEFAULT_DOT", field)
                    .or_else(|| attribute("DEFAULT_SEMICOLON", field)),
                "punctuation.bracket" => attribute("DEFAULT_BRACES", field)
                    .or_else(|| attribute("DEFAULT_BRACKETS", field)),
                "tag" => attribute("XML_TAG_NAME", field)
                    .or_else(|| attribute("DEFAULT_MARKUP_TAG", field)),
                "attribute" => attribute("XML_ATTRIBUTE_NAME", field)
                    .or_else(|| attribute("DEFAULT_MARKUP_ATTRIBUTE", field)),
                _ => None,
            })
        {
            add(key, v)?
        }
    }
    if terminal {
        for node in root
            .children()
            .filter(|e| e.has_tag_name("colors"))
            .flat_map(|e| e.children())
        {
            let Some(v) = node.attribute("value") else {
                continue;
            };
            match node.attribute("name") {
                Some("CONSOLE_BACKGROUND_KEY") => add("background", v)?,
                Some("CONSOLE_FOREGROUND_KEY") => add("foreground", v)?,
                _ => (),
            }
        }
        for (i, name) in ANSI.iter().enumerate() {
            if let Some(v) = attribute(&format!("CONSOLE_{name}_OUTPUT"), "FOREGROUND") {
                add(&terminal_ui::key(i), v)?
            }
        }
    }
    anyhow::ensure!(!colors.is_empty(), tr("未发现此区域支持的配色项"));
    let name = root
        .attribute("name")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok((name, colors))
}
pub(super) fn apply(theme: &mut Theme, settings: &Settings, scope: &str) {
    let light = theme.mode == ThemeMode::Light;
    let style = &mut Arc::make_mut(&mut theme.highlight_theme).style;
    for name in std::iter::once("global").chain((scope != "global").then_some(scope)) {
        let Some(items) = settings.colors.get(&scope_key(name, light)) else {
            continue;
        };
        for &(key, _, _) in CODE {
            let Some(c) = items.get(key) else { continue };
            let color = Hsla::from(rgb(*c));
            let token = serde_json::from_value(serde_json::json!({"color":color})).ok();
            let s = &mut style.syntax;
            match key {
                "keyword" => {
                    s.keyword = token;
                    s.boolean = token;
                    s.tag = token
                }
                "string" => {
                    s.string = token;
                    s.string_special = token;
                    s.string_regex = token
                }
                "comment" => {
                    s.comment = Some(crate::palette::comment_style(color));
                    s.comment_doc = s.comment
                }
                "type" => {
                    s.type_ = token;
                    s.constructor = token;
                    s.enum_ = token
                }
                "number" => s.number = token,
                "function" => s.function = token,
                "property" => {
                    s.property = token;
                    s.attribute = token
                }
                "variable" => {
                    s.variable = token;
                    s.variable_special = token
                }
                "constant" => {
                    s.constant = token;
                    s.variant = token
                }
                "boolean" => s.boolean = token,
                "operator" => s.operator = token,
                "punctuation" => {
                    s.punctuation = token;
                    s.punctuation_delimiter = token;
                    s.punctuation_special = token
                }
                "punctuation.bracket" => s.punctuation_bracket = token,
                "string.escape" => s.string_escape = token,
                "variable.special" => s.variable_special = token,
                "tag" => s.tag = token,
                "attribute" => s.attribute = token,
                "comment.doc" => s.comment_doc = Some(crate::palette::comment_style(color)),
                "background" => style.editor_background = Some(color),
                "foreground" => style.editor_foreground = Some(color),
                _ => (),
            }
        }
    }
}

impl Workspace {
    pub(super) fn scope(&self) -> &'static str {
        if self.page == Page::Settings {
            return self.color_scope;
        }
        if self.overlay == Overlay::Search
            && let Some(preview) = &self.reading.preview
        {
            return language(preview.source.path());
        }
        self.selected.as_deref().map(language).unwrap_or("global")
    }

    pub(super) fn clear_color_input(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.theme_cursor,
            Some((theme_picker::Picker::Colors(_), _))
        ) {
            self.theme_cursor = None;
        }
        self.palette = None;
        self.color_input.update(cx, |i, cx| i.set_value("", w, cx));
    }

    fn color_entries(&self, terminal: bool, cx: &App) -> Vec<(String, String, Rgba)> {
        let style = &cx.theme().highlight_theme.style;
        if terminal {
            [16, 17]
                .into_iter()
                .chain(0..16)
                .map(|i| {
                    (
                        terminal_ui::key(i),
                        match i {
                            16 => tr("正文").into(),
                            17 => tr("背景").into(),
                            _ => format!("ANSI {i}"),
                        },
                        terminal_ui::preview(i, cx),
                    )
                })
                .collect::<Vec<_>>()
        } else {
            CODE.iter()
                .map(|&(key, name, _)| {
                    let color = match key {
                        "background" => style.editor_background,
                        "foreground" => style.editor_foreground,
                        _ => style.syntax.style(key).and_then(|s| s.color),
                    }
                    .unwrap_or(cx.theme().foreground);
                    (key.to_string(), tr(name).into(), color.to_rgb())
                })
                .collect()
        }
    }

    pub(super) fn color_controls(&self, terminal: bool, cx: &mut Context<Self>) -> AnyElement {
        let scope = if terminal {
            Scope {
                name: "terminal",
                light: terminal_ui::light(&self.settings, cx),
            }
        } else {
            Scope {
                name: self.color_scope,
                light: cx.theme().mode == ThemeMode::Light,
            }
        };
        let scope_key = scope.key();
        let idx = usize::from(terminal);
        let selected = self.color_item[idx];
        let entries = self.color_entries(terminal, cx);
        let (key, label, active) = entries[selected].clone();
        let view = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .mt_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when(!terminal, |d| {
                        d.child(
                            Button::new("color-language")
                                .small()
                                .icon(IconName::ChevronsUpDown)
                                .label(if self.color_scope == "global" {
                                    tr("全局默认")
                                } else {
                                    self.color_scope
                                })
                                .dropdown_menu(move |mut menu, _, _| {
                                    for name in std::iter::once("global").chain(
                                        alula_code::syntax_profiles().iter().map(|p| p.id.editor()),
                                    ) {
                                        let view = view.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(if name == "global" {
                                                tr("全局默认")
                                            } else {
                                                name
                                            })
                                            .on_click(move |_, w, cx| {
                                                let _ = view.update(cx, |s, cx| {
                                                    s.color_scope = name;
                                                    s.clear_color_input(w, cx);
                                                    cx.notify()
                                                });
                                            }),
                                        )
                                    }
                                    menu
                                }),
                        )
                    })
                    .child(self.theme_picker(theme_picker::Picker::Colors(scope), cx))
                    .child(
                        Button::new("save-scheme")
                            .debug_selector(|| "save-scheme".into())
                            .small()
                            .label(tr("另存为…"))
                            .tooltip(tr("将当前颜色保存为新方案"))
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.begin_save_scheme(scope, w, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("import-icls")
                            .debug_selector(|| "import-icls".into())
                            .small()
                            .label(tr("导入 JetBrains 配色…"))
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.import_colors(scope, w, cx)),
                            ),
                    )
                    .child(
                        Button::new("reset-palette")
                            .debug_selector(|| "reset-palette".into())
                            .small()
                            .label(if !terminal && self.color_scope != "global" {
                                tr("恢复全局继承")
                            } else {
                                tr("恢复默认")
                            })
                            .disabled(!self.settings.colors.contains_key(&scope_key))
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.choose_scheme(scope, 0, w, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(entries.into_iter().enumerate().map(|(i, (_, name, c))| {
                        div()
                            .id(("color-token", i))
                            .debug_selector(|| format!("color-token-{i}"))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .when(terminal, |d| d.w(rems(5.75)).px_1())
                            .py_1()
                            .rounded_md()
                            .hover(|d| d.bg(cx.theme().muted))
                            .when(i == selected, |d| d.bg(cx.theme().accent))
                            .child(
                                div()
                                    .size(px(13.))
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .bg(c),
                            )
                            .child(name)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.color_item[idx] = i;
                                s.clear_color_input(w, cx);
                                cx.notify()
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(format!("{label}   #{:06X}", hex_value(active)))
                    .child(self.palette_button(active, false, cx))
                    .child(
                        div()
                            .debug_selector(|| "color-hex".into())
                            .w(px(125.))
                            .child(Input::new(&self.color_input).small()),
                    )
                    .child(
                        Button::new("save-color")
                            .debug_selector(|| "apply-color".into())
                            .small()
                            .label(tr("应用颜色"))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(value) = parse_hex(&s.color_input.read(cx).value()) {
                                    let mut p = s.settings.clone();
                                    p.color_schemes.selected.remove(&scope_key);
                                    p.colors
                                        .entry(scope_key.clone())
                                        .or_default()
                                        .insert(key.clone(), value);
                                    if s.update_colors(p, w, cx) {
                                        s.toast(tr("已更新配色"), cx);
                                    }
                                } else {
                                    s.warn_toast(tr(INVALID_HEX), cx);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Colors, Settings, Theme, ThemeMode, apply, hex_value, read_scheme};

    #[test]
    fn fine_grained_colors_override_inherited_tokens_in_any_map_order() {
        let mut theme = Theme {
            mode: ThemeMode::Light,
            ..Default::default()
        };
        crate::palette::apply(&mut theme, false, None);
        let mut settings = Settings::default();
        let mut global = Colors::new();
        for (key, value) in [
            ("keyword", 0x102030),
            ("variable", 0x405060),
            ("property", 0x708090),
            ("comment", 0xa0b0c0),
        ] {
            global.insert(key.into(), value);
        }
        settings
            .colors
            .insert("global-light".into(), global.clone());
        apply(&mut theme, &settings, "go");
        let color = |theme: &Theme, name: &str| {
            hex_value(
                theme
                    .highlight_theme
                    .style
                    .syntax
                    .style(name)
                    .unwrap()
                    .color
                    .unwrap()
                    .to_rgb(),
            )
        };
        for (key, parent) in [
            ("boolean", "keyword"),
            ("tag", "keyword"),
            ("attribute", "property"),
            ("variable.special", "variable"),
            ("comment.doc", "comment"),
        ] {
            assert_eq!(color(&theme, key), global[parent], "{key}");
        }
        let mut xml = String::from("<scheme><attributes>");
        let slots = [
            ("boolean", "DEFAULT_BOOLEAN"),
            ("operator", "DEFAULT_OPERATION_SIGN"),
            ("punctuation", "DEFAULT_COMMA"),
            ("punctuation.bracket", "DEFAULT_PARENTHS"),
            ("string.escape", "DEFAULT_VALID_STRING_ESCAPE"),
            ("variable.special", "DEFAULT_PARAMETER"),
            ("tag", "HTML_TAG_NAME"),
            ("attribute", "HTML_ATTRIBUTE_NAME"),
            ("comment.doc", "DEFAULT_DOC_COMMENT"),
        ];
        for (i, (_, name)) in slots.iter().enumerate() {
            xml.push_str(&format!(r#"<option name="{name}"><value><option name="FOREGROUND" value="ea22{i:02x}"/></value></option>"#));
        }
        xml.push_str("</attributes></scheme>");
        let (_, extra) = read_scheme(&xml, false).unwrap();
        global.extend(extra);
        settings.colors.insert("global-light".into(), global);
        apply(&mut theme, &settings, "go");
        for (i, (key, _)) in slots.into_iter().enumerate() {
            assert_eq!(color(&theme, key), 0xea2200 + i as u32, "{key}");
        }
        assert_eq!(color(&theme, "punctuation.delimiter"), 0xea2202);
    }

    #[test]
    fn icls_separates_variables_and_constants() {
        for name in ["DEFAULT_CONSTANT", "DEFAULT_STATIC_FINAL_FIELD"] {
            let xml = format!(
                r#"<scheme><attributes>
                <option name="DEFAULT_LOCAL_VARIABLE"><value><option name="FOREGROUND" value="ff4588"/></value></option>
                <option name="{name}"><value><option name="FOREGROUND" value="11ccaa"/></value></option>
            </attributes></scheme>"#
            );
            let (_, colors) = read_scheme(&xml, false).unwrap();
            assert_eq!(colors["variable"], 0xff4588);
            assert_eq!(colors["constant"], 0x11ccaa);
            assert!(read_scheme(&xml, true).is_err());
        }
    }

    #[test]
    fn icls_recognizes_inheritance_terminal_and_bad_input() {
        let xml = r#"<scheme><attributes><option name="BASE"><value><option name="FOREGROUND" value="ab1234"/></value></option><option name="DEFAULT_KEYWORD" baseAttributes="BASE"/><option name="CONSOLE_GREEN_OUTPUT" baseAttributes="BASE"/></attributes></scheme>"#;
        assert_eq!(read_scheme(xml, false).unwrap().1["keyword"], 0xab1234);
        assert_eq!(read_scheme(xml, true).unwrap().1["ansi2"], 0xab1234);
        assert!(read_scheme("<code_scheme/>", false).is_err());
        assert!(read_scheme(&xml.replace("ab1234", "not-a-color"), false).is_err());
    }
}
