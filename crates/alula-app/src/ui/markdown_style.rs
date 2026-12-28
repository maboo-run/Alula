//! Markdown styles are local data. Ignore neither typos nor invalid ranges:
//! validate the whole file before changing any preference.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
mod assets;
mod css;
mod fonts;
mod rules;
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Import {
    #[serde(skip)]
    assets: assets::Bundle,
    #[serde(skip)]
    staged: Option<tempfile::TempDir>,
    #[serde(skip)]
    mono: Option<String>,
    name: String,
    #[serde(skip)]
    scales: [u16; 6],
    font_size: Option<u8>,
    font_family: Option<String>,
    line_height: Option<u8>,
    // Legacy JSON property. Accept for compatibility, never apply to the page.
    column_width: Option<u8>,
    numbered_headings: Option<bool>,
    #[serde(default)]
    light: BTreeMap<String, String>,
    #[serde(default)]
    dark: BTreeMap<String, String>,
}
type Palette = BTreeMap<String, u32>;
const PRESETS: [&str; 3] = ["默认", "暖纸", "海蓝"];

pub(super) fn choices(p: &Settings) -> theme_picker::Choices<'_> {
    let current = p
        .markdown_theme_name
        .as_ref()
        .and_then(|active| p.markdown_themes.keys().position(|n| n == active))
        .map_or_else(
            || usize::from(p.markdown_theme).min(PRESETS.len() - 1),
            |i| i + PRESETS.len(),
        );
    theme_picker::Choices {
        names: PRESETS
            .into_iter()
            .chain(p.markdown_themes.keys().map(String::as_str))
            .collect(),
        presets: PRESETS.len(),
        current,
    }
}

fn parse(text: &str) -> Result<(Import, Palette, Palette)> {
    ensure!(text.len() <= 65536, tr("配置文件不能超过 64 KB"));
    let config: Import = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    ensure!(
        !config.name.trim().is_empty()
            && config.name.chars().count() <= 36
            && !config.name.contains(char::is_control),
        tr("请提供 1–36 字的主题名称")
    );
    ensure!(
        config
            .font_family
            .as_ref()
            .is_none_or(|v| !v.trim().is_empty()
                && v.len() <= 128
                && !v.contains(char::is_control)),
        tr("字体名称无效")
    );
    ensure!(
        config.font_size.is_none_or(|n| (12..=24).contains(&n)),
        tr("字号应为 12–24")
    );
    ensure!(
        config.line_height.is_none_or(|n| (135..=200).contains(&n)),
        tr("行高应为 135–200")
    );
    ensure!(
        config
            .column_width
            .is_none_or(|n| n == 0 || (40..=80).contains(&n)),
        tr("栏宽应为 40–80 或 0（全宽）")
    );
    let colors = |map: &BTreeMap<String, String>| -> Result<Palette> {
        map.iter()
            .map(|(key, v)| {
                ensure!(
                    matches!(
                        key.as_str(),
                        "background"
                            | "text"
                            | "heading"
                            | "link"
                            | "quote"
                            | "accent"
                            | "inlineCode"
                            | "tableHeader"
                            | "tableBorder"
                            | "tableStripe"
                            | "highlight"
                    ),
                    tf!("未知颜色项 {key}", "Unknown color key {key}")
                );
                ensure!(
                    v.starts_with('#')
                        && v.len() == 7
                        && v[1..].bytes().all(|b| b.is_ascii_hexdigit()),
                    tf!("{key} 需要 #RRGGBB 颜色", "{key} requires a #RRGGBB color")
                );
                Ok((key.clone(), u32::from_str_radix(&v[1..], 16)?))
            })
            .collect()
    };
    let light = colors(&config.light)?;
    let dark = colors(&config.dark)?;
    ensure!(
        !light.is_empty()
            || !dark.is_empty()
            || config.font_size.is_some()
            || config.font_family.is_some()
            || config.line_height.is_some()
            || config.numbered_headings.is_some(),
        tr("没有可应用的样式")
    );
    Ok((config, light, dark))
}

#[derive(Clone, Copy)]
pub(super) struct Paint {
    pub paper: Hsla,
    pub text: Hsla,
    pub heading: Hsla,
    pub link: Hsla,
    pub quote: Hsla,
    pub accent: Hsla,
    pub code: Hsla,
    pub header: Hsla,
    pub border: Hsla,
    pub stripe: Hsla,
    pub highlight: Hsla,
    pub code_text: Option<Hsla>,
    pub code_block: Option<Hsla>,
    pub mark_text: Option<Hsla>,
    pub quote_bg: Option<Hsla>,
    pub levels: [Option<Hsla>; 6],
    pub scales: [u16; 6],
}
impl Paint {
    pub fn new(p: &Settings, cx: &App) -> Self {
        let t = cx.theme();
        let mut s = Self {
            paper: t.background,
            text: t.foreground,
            heading: t.foreground,
            link: t.primary,
            quote: t.muted_foreground,
            accent: t.primary,
            code: t.accent,
            header: t.muted.opacity(0.85),
            stripe: t.muted.opacity(0.30),
            border: t.foreground.opacity(0.16),
            code_text: None,
            code_block: None,
            mark_text: None,
            quote_bg: None,
            levels: [None; 6],
            scales: if p.markdown_theme == 3 {
                p.markdown_css_scales
            } else {
                [0; 6]
            },
            highlight: rgba(0xffcb464d).into(),
        };
        let dark = t.is_dark();
        let mut apply = |k: &str, c: Hsla| match k {
            "background" => s.paper = c,
            "text" => s.text = c,
            "heading" => s.heading = c,
            "link" => s.link = c,
            "quote" => s.quote = c,
            "accent" => s.accent = c,
            "inlineCode" => s.code = c,
            "tableHeader" => s.header = c,
            "tableBorder" => s.border = c,
            "tableStripe" => s.stripe = c,
            "highlight" => s.highlight = c,
            "codeText" => s.code_text = Some(c),
            "codeBlock" => s.code_block = Some(c),
            "markText" => s.mark_text = Some(c),
            "quoteBackground" => s.quote_bg = Some(c),
            "heading1" | "heading2" | "heading3" | "heading4" | "heading5" | "heading6" => {
                s.levels[(k.as_bytes()[7] - b'1') as usize] = Some(c)
            }
            _ => (),
        };
        match p.markdown_theme {
            1 | 2 => {
                let colors = match (p.markdown_theme, dark) {
                    (1, false) => [
                        0xfffbf1, 0x49392d, 0x743e1b, 0x956520, 0x806b55, 0xf3e9d6, 0xe3d5bd,
                        0xfaf4e6,
                    ],
                    (1, true) => [
                        0x27221e, 0xeddcca, 0xffcd94, 0xf1b978, 0xc3ae97, 0x413630, 0x625445,
                        0x322b25,
                    ],
                    (_, false) => [
                        0xf5fafc, 0x213b4b, 0x125668, 0x006a9c, 0x526f80, 0xe0eef2, 0xb8d0db,
                        0xeff6f8,
                    ],
                    (_, true) => [
                        0x14242d, 0xd7e9ed, 0x93dfdb, 0x74c7f0, 0x9bb8c6, 0x263f4d, 0x405d6b,
                        0x1a2e3b,
                    ],
                };
                for (key, c) in [
                    "background",
                    "text",
                    "heading",
                    "link",
                    "quote",
                    "tableHeader",
                    "tableBorder",
                    "tableStripe",
                    "accent",
                    "inlineCode",
                ]
                .into_iter()
                .zip(colors.into_iter().chain([colors[3], colors[5]]))
                {
                    apply(key, rgb(c).into());
                }
            }
            3 => {
                if let Some(values) = p.colors.get(if dark {
                    "markdown-dark"
                } else {
                    "markdown-light"
                }) {
                    for (k, v) in values {
                        apply(k, rgb(*v).into());
                    }
                }
            }
            _ => (),
        }
        s
    }
}

fn read(path: &Path, limit: usize) -> Result<String> {
    let Some((parent, file)) = path.parent().zip(path.file_name()) else {
        anyhow::bail!(tr("请选择 CSS 或 JSON 文件"))
    };
    let root = parent.canonicalize()?;
    Ok(String::from_utf8(assets::local(
        &root,
        Path::new(file),
        limit,
    )?)?)
}

impl Import {
    fn resolve(
        mut self,
        mut theme: alula_platform::MarkdownTheme,
        light: Palette,
        dark: Palette,
        css: bool,
        w: &Window,
    ) -> alula_platform::MarkdownTheme {
        self.assets.fonts.register(w);
        theme.mono = self
            .mono
            .as_deref()
            .and_then(|f| self.assets.fonts.family(f, w));
        theme.scales = self.scales;
        theme.light = light;
        theme.dark = dark;
        if let Some(n) = self.font_size {
            theme.size = n;
        }
        if let Some(f) = self.font_family {
            theme.font = if css {
                self.assets.fonts.family(&f, w)
            } else {
                Some(f)
            };
        }
        if let Some(n) = self.line_height {
            theme.leading = n;
        }
        if let Some(n) = self.numbered_headings {
            theme.numbered = n;
        }
        theme
    }
}

// Load only the selected theme on startup. GPUI retains registered fonts
// for the lifetime of its text system.
pub(super) fn restore_fonts(
    p: &Settings,
    store: &SettingsStore,
    w: &Window,
    loaded: &mut std::collections::BTreeSet<String>,
) -> Option<String> {
    let name = p.markdown_theme_name.as_ref()?;
    let id = p.markdown_sources.get(name)?;
    if !loaded.contains(id) {
        if assets::restore(store, name, id, w).is_err() {
            return Some(tf!(
                "「{name}」的主题资源无法读取，请重新导入",
                "Can’t read assets for “{name}”. Import the theme again"
            ));
        }
        loaded.insert(id.clone());
    }
    None
}

impl Workspace {
    // Publish new settings before retiring the previous copy. Uncommitted
    // directories belong to TempDir and are discarded on failure or close.
    fn commit_library(
        &mut self,
        p: Settings,
        dirs: Vec<tempfile::TempDir>,
        cx: &mut Context<Self>,
    ) {
        if let Some(store) = &self.settings_store {
            if let Err(e) = store.save(&p) {
                self.style_notice = Some(tf!("无法保存主题 · {e}", "Couldn’t save theme · {e}"));
                cx.notify();
                return;
            }
            for d in dirs {
                self.loaded_theme_fonts
                    .insert(d.path().file_name().unwrap().to_string_lossy().into_owned());
                let _ = d.keep();
            }
            for (name, id) in &self.settings.markdown_sources {
                if !p.markdown_sources.values().any(|v| v == id)
                    && let Err(e) = assets::remove(store, name, id)
                {
                    self.style_notice = Some(tf!(
                        "未能清理「{name}」的旧副本 · {e}",
                        "Couldn’t remove old copy of “{name}” · {e}"
                    ));
                }
            }
        }
        self.loaded_theme_fonts
            .retain(|id| p.markdown_sources.values().any(|v| v == id));
        self.settings = p;
        self.reformat_markdown(cx);
        cx.notify();
    }

    fn import_markdown_style(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        let fixture = self.style_choice.take();
        #[cfg(not(test))]
        let fixture: Option<Vec<PathBuf>> = None;
        let root = self.settings_store.as_ref().map(SettingsStore::themes_dir);
        #[cfg(not(test))]
        if root.is_none() {
            self.style_notice = Some(tr("Alula 设置目录不可用").into());
            cx.notify();
            return;
        }
        let pick = fixture.is_none().then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(tr("导入 Markdown 主题（CSS / JSON）").into()),
            })
        });
        cx.spawn_in(w, async move |weak, cx| {
            let paths = if let Some(paths) = fixture {
                paths
            } else {
                let Some(pick) = pick else { return };
                let Ok(Ok(Some(paths))) = pick.await else {
                    return;
                };
                paths
            };
            let (themes, mut errors) = cx
                .background_executor()
                .spawn(async move {
                    let mut themes = Vec::new();
                    let mut errors = Vec::new();
                    let mut seen = std::collections::BTreeSet::new();
                    for path in paths {
                        let css = path
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("css"));
                        let result = if css {
                            read(&path, 512 * 1024).and_then(|text| css::load(&path, &text))
                        } else if path
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
                        {
                            read(&path, 65536).and_then(|text| parse(&text))
                        } else {
                            Err(anyhow::anyhow!(tr("请导入 CSS 或 JSON 文件")))
                        };
                        match result {
                            Ok((v, light, dark)) => {
                                // Selecting both variants of a CSS pair imports one theme.
                                let name = v.name.trim().to_owned();
                                if seen.insert(name.clone()) {
                                    themes.push((name, v, light, dark, css));
                                }
                            }
                            Err(e) => errors.push(format!(
                                "{} · {e}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            )),
                        }
                    }
                    (themes, errors)
                })
                .await;
            let local = themes.iter().any(|(_, v, ..)| v.assets.has_local_fonts());
            let hosts = themes
                .iter()
                .flat_map(|(_, v, ..)| v.assets.hosts())
                .collect::<std::collections::BTreeSet<_>>();
            let web = !hosts.is_empty();
            let (allow_local, mut downloads) = if local || web {
                let mut detail =
                    tr("请只加载来自可信主题的字体。仅用系统字体也能导入配色与样式。").to_owned();
                let mut options = vec![tr("仅用系统字体")];
                if local {
                    detail.push_str(tr("本地字体包括主题目录内和 CSS 中内嵌的字体。"));
                    options.push(tr("仅使用本地字体"));
                }
                if web {
                    detail.push_str(&tf!(
                        "网络字体将从 {} 直接下载，并保存在 Alula 内。",
                        "Remote fonts will be downloaded directly from {} and saved in Alula.",
                        hosts.into_iter().collect::<Vec<_>>().join("、")
                    ));
                    options.push(if local {
                        tr("加载本地并下载字体")
                    } else {
                        tr("下载字体")
                    });
                }
                let Ok(answer) = weak.update_in(cx, |_, w, cx| {
                    prompt::ask(
                        w,
                        PromptLevel::Warning,
                        tr("允许加载主题附带的字体？"),
                        Some(&detail),
                        &options,
                        cx,
                    )
                }) else {
                    return;
                };
                let Ok(choice) = answer.await else { return };
                let download = web && choice == options.len() - 1;
                (
                    local && (choice == 1 || download),
                    if download { 12 } else { 0 },
                )
            } else {
                (false, 0)
            };
            let (themes, errors) = cx
                .background_executor()
                .spawn(async move {
                    let mut prepared = Vec::new();
                    for (name, mut v, light, dark, css) in themes {
                        v.assets.load_fonts(allow_local, &mut downloads).await;
                        if css && let Some(root) = &root {
                            match v.assets.stage(root, &name) {
                                Ok(dir) => v.staged = Some(dir),
                                Err(e) => {
                                    errors.push(tf!(
                                        "{name} · 无法保存主题副本 · {e}",
                                        "{name} · Couldn’t save theme copy · {e}"
                                    ));
                                    continue;
                                }
                            }
                        }
                        prepared.push((name, v, light, dark, css));
                    }
                    (prepared, errors)
                })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                s.style_warning = themes.iter().find_map(|(name, v, ..)| {
                    v.assets
                        .warnings
                        .first()
                        .map(|msg| format!("{name} · {msg}"))
                });
                s.style_notice = errors.first().map(|e| {
                    tf!(
                        "{} 个主题导入失败 · {e}",
                        "Theme imports failed: {} · {e}",
                        errors.len()
                    )
                });
                if themes.is_empty() {
                    cx.notify();
                    return;
                }
                let mut p = s.settings.clone();
                let mut dirs = vec![];
                // Save any edits before overwriting a same-name entry.
                p.select_markdown_theme(0, None);
                let first = themes[0].0.clone();
                for (name, mut v, light, dark, css) in themes {
                    p.markdown_sources.remove(&name);
                    if let Some(dir) = v.staged.take() {
                        p.markdown_sources.insert(
                            name.clone(),
                            dir.path()
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .into_owned(),
                        );
                        dirs.push(dir);
                    }
                    let theme = v.resolve(p.markdown_defaults(), light, dark, css, w);
                    p.markdown_themes.insert(name, theme);
                }
                p.select_markdown_theme(3, Some(&first));
                s.commit_library(p, dirs, cx);
            });
        })
        .detach();
    }

    pub(super) fn choose_markdown_theme(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index < PRESETS.len() {
            self.settings.select_markdown_theme(index as u8, None);
        } else if let Some(name) = self
            .settings
            .markdown_themes
            .keys()
            .nth(index - PRESETS.len())
            .cloned()
        {
            self.settings.select_markdown_theme(3, Some(&name));
        } else {
            return;
        }
        self.style_notice = None;
        self.style_warning = self.settings_store.as_ref().and_then(|store| {
            restore_fonts(&self.settings, store, w, &mut self.loaded_theme_fonts)
        });
        self.reformat_markdown(cx);
        self.save_settings();
        cx.notify();
    }

    pub(super) fn remove_markdown_theme(
        &mut self,
        name: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = if self.settings.markdown_theme_name.as_ref() == Some(&name) {
            tr("将切回默认主题，并删除 Alula 中的主题副本。原始文件会保留。")
        } else {
            tr("将删除 Alula 中的主题副本。原始文件会保留。")
        };
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            &tf!("删除主题「{name}」？", "Delete theme “{name}”?"),
            Some(detail),
            &[tr("取消"), tr("删除")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = weak.update(cx, |s, cx| {
                let mut p = s.settings.clone();
                if p.markdown_theme_name.as_ref() == Some(&name) {
                    p.select_markdown_theme(0, None);
                }
                p.markdown_themes.remove(&name);
                p.markdown_sources.remove(&name);
                s.style_notice = None;
                s.style_warning = None;
                s.commit_library(p, vec![], cx);
            });
        })
        .detach();
    }

    pub(super) fn markdown_themes(&self, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.theme_picker(theme_picker::Picker::Markdown, cx);
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .child(
                div().flex().items_center().gap_2().child(picker).child(
                    Button::new("markdown-import")
                        .debug_selector(|| "markdown-import".into())
                        .small()
                        .ghost()
                        .icon(IconName::Folder)
                        .label(tr("导入主题…"))
                        .on_click(cx.listener(|s, _, w, cx| s.import_markdown_style(w, cx))),
                ),
            )
            .when_some(self.style_warning.clone(), |d, msg| {
                d.child(
                    div()
                        .max_w(px(270.))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(msg),
                )
            })
            .when_some(self.style_notice.clone(), |d, n| {
                d.child(
                    div()
                        .max_w(px(270.))
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(n),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    #[test]
    fn markdown_style_example_and_validation() {
        let (v, light, dark) = parse(include_str!("../../../../docs/markdown-style.json")).unwrap();
        assert_eq!(v.name, "青竹");
        assert_eq!(light["heading"], 0x164d40);
        assert_eq!(dark["text"], 0xddebe2);
        for bad in [
            r#"{"name":"x"}"#,
            r#"{"name":"x","fontSize":25}"#,
            r#"{"name":"x","lineHeight":134}"#,
            r#"{"name":"x","columnWidth":25}"#,
            r#"{"name":"x","fontSize":16,"css":"body{}"}"#,
            r##"{"name":"x","dark":{"bad":"#abcdef"}}"##,
            r##"{"name":"x","light":{"heading":"#f00"}}"##,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse(&" ".repeat(65537)).is_err());
    }
}
