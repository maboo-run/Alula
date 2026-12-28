//! Port of macOS WingStyle and CodePalette. Keep surfaces distinct from code colors.
use gpui::{HighlightStyle, Hsla, px, rgb};
use gpui_component::{Theme, ThemeMode, highlighter::ThemeStyle};
use std::sync::Arc;

/// GPUI Component ships just the JSON profile in its minimal build.
/// Register our existing parsers before any InputState creates a highlighter.
pub fn register_languages() {
    use gpui_component::highlighter::{LanguageConfig, LanguageRegistry};
    let registry = LanguageRegistry::singleton();
    for profile in alula_code::syntax_profiles() {
        let name = profile.id.editor();
        let mut config = LanguageConfig::new(
            name,
            profile.language.clone(),
            vec![],
            &profile.highlights,
            "",
            "",
        );
        if profile.id == alula_code::LanguageId::Markdown {
            // Only parse prose and table cells as inline Markdown. In particular,
            // fenced code containing links or ** tokens must remain literal.
            let inline = "markdown_inline";
            registry.register(
                inline,
                &LanguageConfig::new(
                    inline,
                    tree_sitter_md::INLINE_LANGUAGE.into(),
                    vec![],
                    r#"
                    (strong_emphasis) @property
                    (emphasis) @type
                    (strikethrough) @comment
                    [(code_span) (link_destination) (uri_autolink) (email_autolink)] @string
                    [(link_label) (link_text) (image_description)] @function
                    (backslash_escape) @string.escape
                    "#,
                    "",
                    "",
                ),
            );
            config.injection_languages.push(inline.into());
            config.injections = r#"([(inline) (pipe_table_cell)] @injection.content
                (#set! injection.language "markdown_inline"))
            "#
            .into();
        }
        registry.register(name, &config);
        if profile.id == alula_code::LanguageId::Json {
            // Unregistered language names otherwise resolve to JSON in the host.
            registry.register(
                "text",
                &LanguageConfig::new("text", profile.language.clone(), vec![], "", "", ""),
            );
        }
    }
}

pub fn diff_word_tint(left: bool) -> Hsla {
    if left {
        gpui::hsla(0., 0.72, 0.50, 0.24)
    } else {
        gpui::hsla(0.38, 0.66, 0.45, 0.24)
    }
}

/// The foreground and the smaller changed-word background are independent.
/// Only visible rows need to resolve colors when the appearance changes.
pub fn diff_styles<'a>(
    line: &'a alula_code::DiffLine,
    left: bool,
    theme: &'a Theme,
) -> impl Iterator<Item = (std::ops::Range<usize>, HighlightStyle)> + 'a {
    let syntax = &theme.highlight_theme.style.syntax;
    let colors = line.highlights.iter().filter_map(|span| {
        syntax
            .style(span.kind)
            .map(|style| (span.range.clone(), style))
    });
    let tint = diff_word_tint(left);
    let words = line.changed.iter().map(move |r| {
        (
            r.clone(),
            HighlightStyle {
                background_color: Some(tint),
                ..Default::default()
            },
        )
    });
    gpui::combine_highlights(colors, words)
}

pub fn comment_style(color: Hsla) -> ThemeStyle {
    serde_json::from_value(serde_json::json!({"color":color, "font_style":"italic"}))
        .expect("valid comment style")
}

pub fn apply_settings(theme: &mut Theme, settings: &alula_platform::Settings) {
    let accent = settings
        .custom_accent
        .filter(|c| *c <= 0xffffff)
        .or_else(|| {
            [0x276ad8, 0x087e75, 0x7750bb, 0xb34c19]
                .get(settings.accent.wrapping_sub(1) as usize)
                .copied()
        });
    apply(theme, settings.vivid_syntax, accent);
}

// Pick the higher-contrast button label by relative sRGB luminance.
fn button_text(color: u32) -> Hsla {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let c = rgb(color);
    let luminance = 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    rgb(if luminance > 0.179 {
        0x000000
    } else {
        0xffffff
    })
    .into()
}

pub(super) fn apply(theme: &mut Theme, vivid: bool, custom: Option<u32>) {
    let dark = theme.mode == ThemeMode::Dark;
    let color = |light, dark_value| Hsla::from(rgb(if dark { dark_value } else { light }));
    // NSColor window/controlBackgroundColor, sampled in Aqua/DarkAqua on macOS.
    // Main hosting surface visually matched to the original app; sidebar retains NSColor.
    let background = color(0xffffff, 0x23282b);
    let surface = color(0xffffff, 0x1e1e1e);
    let label = color(0x000000, 0xffffff).alpha(0.847);
    let secondary_label = color(0x000000, 0xffffff).alpha(if dark { 0.549 } else { 0.498 });
    let accent = custom
        .map(|c| Hsla::from(rgb(c)))
        .unwrap_or_else(|| color(0x5263c9, 0x96a6ff));
    let hover = color(0x000000, 0xffffff).alpha(0.045);
    let selected = accent.alpha(0.14);
    let border = color(0x000000, 0xffffff).alpha(0.098);
    theme.font_size = px(16.);
    theme.radius = px(12.);
    theme.background = background;
    theme.foreground = label;
    theme.sidebar = surface;
    theme.sidebar_foreground = label;
    theme.sidebar_border = border.alpha(0.049);
    theme.sidebar_accent = selected;
    theme.sidebar_accent_foreground = label;
    theme.sidebar_primary = accent;
    theme.sidebar_primary_foreground = label;
    theme.border = border;
    theme.input = border;
    theme.muted = background.blend(hover);
    theme.muted_foreground = secondary_label;
    theme.accent = selected;
    theme.accent_foreground = label;
    theme.primary = accent;
    theme.primary_hover = accent.alpha(0.85);
    theme.primary_active = accent.alpha(0.7);
    theme.primary_foreground = custom
        .map(button_text)
        .unwrap_or_else(|| color(0xffffff, 0x1e1e1e));
    theme.secondary = background.blend(hover);
    theme.secondary_hover = background.blend(accent.alpha(0.10));
    theme.secondary_active = background.blend(selected);
    theme.secondary_foreground = label;
    theme.popover = color(0xfafafd, 0x2c3036);
    theme.popover_foreground = label;
    theme.title_bar = background;
    theme.title_bar_border = border;
    theme.tab = background;
    theme.tab_foreground = secondary_label;
    theme.tab_active = color(0xffffff, 0x555555);
    theme.tab_active_foreground = label;
    theme.tab_bar = background;
    theme.tab_bar_segmented = background.blend(hover);
    theme.list = background;
    theme.list_hover = hover;
    theme.list_active = selected;
    theme.list_active_border = selected;
    theme.table = background;
    theme.table_even = background;
    theme.list_even = background;
    theme.list_head = surface;
    theme.accordion = background;
    theme.accordion_hover = hover;
    theme.group_box = background;
    theme.group_box_foreground = label;
    theme.table_head = surface;
    theme.table_head_foreground = label;
    theme.table_hover = hover;
    theme.table_active = selected;
    theme.table_active_border = selected;
    theme.table_row_border = border;
    theme.selection = accent.alpha(0.25);
    theme.ring = accent.alpha(0.5);
    theme.caret = label;
    theme.link = accent;
    theme.switch = color(0xdddddd, 0x555555);
    theme.switch_thumb = rgb(0xffffff).into();
    let syntax = Arc::make_mut(&mut theme.highlight_theme);
    syntax.name = if vivid { "Aurora" } else { "Alula" }.into();
    syntax.style.editor_background = Some(color(0xffffff, 0x181a1c));
    syntax.style.editor_foreground = Some(color(0x252932, 0xbcbec4));
    syntax.style.editor_active_line = Some(color(0x000000, 0xffffff).alpha(0.025));
    syntax.style.editor_line_number = Some(secondary_label);
    syntax.style.editor_active_line_number = Some(label);
    let token = |light, dark| -> Option<ThemeStyle> {
        Some(
            serde_json::from_value(serde_json::json!({"color": color(light, dark)}))
                .expect("valid code palette color"),
        )
    };
    let s = &mut syntax.style.syntax;
    s.keyword = if vivid {
        token(0xaf156b, 0xff82b2)
    } else {
        token(0x0033b3, 0xcc895f)
    };
    s.boolean = s.keyword;
    s.string = if vivid {
        token(0x007957, 0x8ae6b1)
    } else {
        token(0x067d17, 0x6aab73)
    };
    s.string_escape = token(0xa1431b, 0xf2ac71);
    s.string_regex = s.string;
    s.string_special = s.string;
    s.comment = Some(comment_style(color(0x647283, 0x909aa8)));
    s.comment_doc = s.comment;
    s.number = if vivid {
        token(0x9d4516, 0xffbd81)
    } else {
        token(0x1750eb, 0x2aacb8)
    };
    s.type_ = if vivid {
        token(0x006bb2, 0x77d3ff)
    } else {
        token(0x006f77, 0x65c8c4)
    };
    s.constructor = s.type_;
    s.function = if vivid {
        token(0x6246ba, 0xbaaaff)
    } else {
        token(0x006296, 0x79b9fa)
    };
    s.property = token(0x82427c, 0xd69dd3);
    s.attribute = s.property;
    s.enum_ = s.type_;
    s.tag = s.keyword;
    s.label = s.property;
    s.variable = token(0x35383e, 0xb9bcc3);
    s.variable_special = s.variable;
    s.constant = token(0x83551a, 0xeeb978);
    s.variant = s.constant;
    s.operator = token(0x252932, 0xbcbec4);
    s.punctuation = s.operator;
    s.punctuation_bracket = s.operator;
    s.punctuation_delimiter = s.operator;
    s.punctuation_special = s.operator;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_colors_change_tokens_only_and_restore_classic() {
        let mut theme = Theme::default();
        apply(&mut theme, false, None);
        let dark = theme.mode == ThemeMode::Dark;
        let surface = theme.background;
        for (vivid, color) in [
            (true, if dark { 0xff82b2 } else { 0xaf156b }),
            (false, if dark { 0xcc895f } else { 0x0033b3 }),
        ] {
            apply(&mut theme, vivid, None);
            assert_eq!(theme.background, surface);
            assert_eq!(
                theme
                    .highlight_theme
                    .style
                    .syntax
                    .style("keyword")
                    .unwrap()
                    .color,
                Some(rgb(color).into())
            );
        }
    }

    #[test]
    fn appearance_switch_updates_surfaces_and_code_together() {
        let mut theme = Theme::default();
        for (mode, surface, code, keyword) in [
            (ThemeMode::Dark, 0x23282b, 0x181a1c, 0xcc895f),
            (ThemeMode::Light, 0xffffff, 0xffffff, 0x0033b3),
            (ThemeMode::Dark, 0x23282b, 0x181a1c, 0xcc895f),
        ] {
            theme.mode = mode;
            apply(&mut theme, false, None);
            assert_eq!(theme.background, Hsla::from(rgb(surface)));
            assert_eq!(
                theme.highlight_theme.style.editor_background,
                Some(rgb(code).into())
            );
            assert_eq!(
                theme
                    .highlight_theme
                    .style
                    .syntax
                    .style("keyword")
                    .unwrap()
                    .color,
                Some(rgb(keyword).into())
            );
        }
    }

    #[test]
    fn native_highlighter_uses_language_queries_in_both_appearances() {
        use alula_code::LanguageId;
        use gpui_component::{Rope, highlighter::SyntaxHighlighter};
        register_languages();
        let samples = [
            (
                "view.go",
                "package view\nfunc Read() int { return 12 }",
                "func",
                "keyword",
            ),
            (
                "view.go",
                "package view\nfunc read(p Store) { p.Find() }",
                "Find",
                "function",
            ),
            ("lib.rs", "pub fn read() -> i32 { 42 }", "fn", "keyword"),
            ("app.py", "def read():\n    return 42", "return", "keyword"),
            (
                "App.java",
                "class App { int run() { return 42; } }",
                "class",
                "keyword",
            ),
            (
                "app.php",
                "<?php function read() { return 42; }",
                "return",
                "keyword",
            ),
            ("view.c", "int main() { return 42; }", "return", "keyword"),
            (
                "app.js",
                "function read() { return 42; }",
                "return",
                "keyword",
            ),
            (
                "app.ts",
                "function read(): number { return 42; }",
                "return",
                "keyword",
            ),
            (
                "app.tsx",
                "const card = <section>Hello</section>;",
                "section",
                "tag",
            ),
            ("values.yml", "name: 你好\ncount: 12", "name", "property"),
            ("values.yaml", "active: true", "true", "boolean"),
            ("test.toml", "limit = 42", "limit", "property"),
            ("test.sh", "echo \"hello\"", "echo", "function"),
            ("index.html", "<div id='a'>Hello</div>", "div", "tag"),
            ("style.css", "p { color: red; }", "color", "property"),
            ("pom.xml", "<root name='a'>你好</root>", "root", "tag"),
            ("api.THRIFT", "service Catalog {}", "service", "keyword"),
            ("app.plist", "<key flag='a'>你好</key>", "flag", "property"),
            ("app.json", r#"{"field": 42}"#, "42", "number"),
            ("doc.MD", "## 开始", "开始", "keyword"),
            ("doc.MD", "## 章节\n\n正文", "章节", "keyword"),
            ("doc.markdown", "开头 **重要**", "重要", "property"),
            ("doc.mkdn", "看 [示例](./demo)", "示例", "function"),
            ("doc.md", "看 [示例](./demo)", "./demo", "string"),
            ("doc.md", "> 示例 `code`", "code", "string"),
            ("doc.md", "```go\nvar x = 1\n```", "```", "keyword"),
        ];
        let mut theme = Theme::default();
        for (file, text, needle, kind) in samples {
            let key = LanguageId::detect(std::path::Path::new(file)).editor();
            let mut editor = SyntaxHighlighter::new(key);
            editor.update(None, &Rope::from(text));
            let byte = text.find(needle).unwrap();
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                theme.mode = mode;
                apply(&mut theme, false, None);
                let runs = editor.styles(&(0..text.len()), &theme.highlight_theme);
                let color = runs
                    .iter()
                    .find(|(r, _)| r.contains(&byte))
                    .and_then(|(_, s)| s.color);
                let expected = theme
                    .highlight_theme
                    .style
                    .syntax
                    .style(kind)
                    .unwrap()
                    .color;
                assert_eq!(color, expected, "{file} {needle} at {byte}: {runs:?}");
            }
        }
    }

    #[test]
    fn identifiers_keep_specific_colors_in_editor_and_diff() {
        use gpui_component::{Rope, highlighter::SyntaxHighlighter};
        register_languages();
        let mut theme = Theme::default();
        apply(&mut theme, false, None);
        let syntax = &theme.highlight_theme.style.syntax;
        for (file, source, tokens) in [
            (
                "sample.go",
                "package demo\nconst MaxRows = 42\nfunc Read(user User) { HTTP := user.Size; user.Send(HTTP) }",
                &[
                    ("MaxRows", "constant"),
                    ("Read", "function"),
                    ("user", "variable"),
                    ("HTTP", "variable"),
                    ("Size", "property"),
                    ("Send", "function"),
                ][..],
            ),
            (
                "sample.rs",
                "const LIMIT: i32 = 42; const X: i32 = LIMIT; fn read() { let count = LIMIT; count.send(); }",
                &[
                    ("LIMIT", "constant"),
                    ("X", "constant"),
                    ("42", "number"),
                    ("count", "variable"),
                    ("send", "function"),
                ],
            ),
            (
                "sample.py",
                "MAX_SIZE = 42\ncount = MAX_SIZE",
                &[("MAX_SIZE", "constant"), ("count", "variable")],
            ),
            (
                "Sample.java",
                "class Sample { static final int LIMIT = 42; static final int maxRow = 3; int read() { int count = LIMIT; return count; } }",
                &[
                    ("LIMIT", "constant"),
                    ("maxRow", "constant"),
                    ("count", "variable"),
                    ("read", "function"),
                ],
            ),
            (
                "sample.c",
                "const int maxRow = 32; int read(int count) { return count + LIMIT; }",
                &[
                    ("maxRow", "constant"),
                    ("LIMIT", "constant"),
                    ("count", "variable"),
                ],
            ),
            (
                "sample.php",
                "<?php const LIMIT = 42; $count = LIMIT;",
                &[("LIMIT", "constant"), ("count", "variable")],
            ),
            (
                "sample.js",
                "const LIMIT = 42; let count = LIMIT; api.call(count);",
                &[
                    ("LIMIT", "constant"),
                    ("count", "variable"),
                    ("call", "function"),
                ],
            ),
            (
                "sample.ts",
                "const maxRow: number = 42; const send = () => {}; let count = 1;",
                &[
                    ("maxRow", "constant"),
                    ("count", "variable"),
                    ("send", "function"),
                ],
            ),
            (
                "sample.tsx",
                "const LIMIT = 42; let count = LIMIT; const view = <Card size={count} />;",
                &[
                    ("LIMIT", "constant"),
                    ("count", "variable"),
                    ("Card", "tag"),
                ],
            ),
            (
                "sample.thift",
                "struct Item { 1: required i64 id }\nservice Catalog { Item lookup() }",
                &[
                    ("Item", "type"),
                    ("id", "property"),
                    ("Catalog", "type"),
                    ("lookup", "function"),
                ],
            ),
            (
                "sample.sh",
                "count=42\necho $count",
                &[("count", "variable")],
            ),
        ] {
            let path = std::path::Path::new(file);
            let mut editor = SyntaxHighlighter::new(alula_code::LanguageId::detect(path).editor());
            editor.update(None, &Rope::from(source));
            let runs = editor.styles(&(0..source.len()), &theme.highlight_theme);
            let diff = alula_code::highlighted_diff(path, "", source, &Default::default()).unwrap();
            for &(name, kind) in tokens {
                let expected = syntax.style(kind).unwrap().color;
                assert!(source.contains(name), "{file} missing {name}");
                for (byte, _) in source.match_indices(name) {
                    let color = runs
                        .iter()
                        .find(|(range, _)| range.contains(&byte))
                        .and_then(|(_, s)| s.color);
                    assert_eq!(
                        color, expected,
                        "{file} editor {name} at {byte} expected {kind}"
                    );
                    let row = source[..byte].matches('\n').count();
                    let col = source[..byte].rsplit('\n').next().unwrap().len();
                    let line = diff[row].new.as_ref().unwrap();
                    let found = line.highlights.iter().find(|h| h.range.contains(&col));
                    let color = found
                        .and_then(|h| syntax.style(h.kind))
                        .and_then(|s| s.color);
                    assert_eq!(color, expected, "{file} diff {name} at {byte}: {found:?}");
                }
            }
        }
    }

    #[test]
    fn markdown_source_inline_ranges_stay_inside_the_requested_row() {
        use gpui_component::{Rope, highlighter::SyntaxHighlighter};
        register_languages();
        let mut theme = Theme::default();
        apply(&mut theme, false, None);
        let mut editor = SyntaxHighlighter::new("markdown");
        let text = "前 **强调**\n其他行 [说明](docs.md)\n\n```\n**原样**\n```";
        editor.update(None, &Rope::from(text));
        let end = text.find('\n').unwrap() + 1;
        let first = editor.styles(&(0..end), &theme.highlight_theme);
        assert_eq!(first.last().unwrap().0.end, end, "{first:?}");
        let literal = text.find("原样").unwrap();
        let code = editor.styles(&(literal..literal + "原样".len()), &theme.highlight_theme);
        assert_eq!(
            code[0].1.color,
            theme
                .highlight_theme
                .style
                .syntax
                .style("string")
                .unwrap()
                .color
        );
    }

    #[test]
    fn changed_word_keeps_its_token_color_when_the_theme_changes() {
        let rows = alula_code::highlighted_diff(
            std::path::Path::new("price.go"),
            "package price\nconst Total = 100",
            "package price\nconst Total = 200",
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let mut theme = Theme::default();
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            theme.mode = mode;
            apply(&mut theme, false, None);
            for (left, line) in [
                (true, rows[1].old.as_ref().unwrap()),
                (false, rows[1].new.as_ref().unwrap()),
            ] {
                let runs: Vec<_> = diff_styles(line, left, &theme).collect();
                let expected = theme.highlight_theme.style.syntax.style("number").unwrap();
                assert!(
                    runs.iter().any(|(r, s)| r.contains(&14)
                        && s.color == expected.color
                        && s.background_color.is_some()),
                    "{runs:?}"
                );
                assert!(runs.windows(2).all(|a| a[0].0.end <= a[1].0.start));
            }
        }
    }
}

#[cfg(test)]
#[test]
fn alula_config_file_colors() {
    for (file, text, kinds) in [
        (
            "values.YML",
            "name: 测试\nactive: true\ncount: 42\n# memo",
            &["property", "boolean", "number", "comment"][..],
        ),
        (
            "project.xml",
            "<root owner=\"张\">值</root><!-- memo -->",
            &["tag", "property", "string", "comment"],
        ),
        (
            "a.toml",
            "name = \"test\"\ncount = 42",
            &["property", "string", "number"],
        ),
        ("a.sh", "# test\necho \"hello\"", &["comment", "string"]),
    ] {
        let path = std::path::Path::new(file);
        let tokens = alula_code::highlight(path, text).unwrap();
        for kind in kinds {
            assert!(
                tokens
                    .iter()
                    .any(|t| t.kind == *kind && text.get(t.range.clone()).is_some()),
                "{file} {kind}: {tokens:?}"
            );
        }
    }
}
