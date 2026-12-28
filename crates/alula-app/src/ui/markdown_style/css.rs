use super::{Import, Palette, rules::Rules};
use alula_platform::i18n::tr;
use anyhow::{Result, ensure};
use std::path::Path;
use svgtypes::Color;

impl Rules<'_> {
    fn color(&self, selectors: &[&str], keys: &[&str], bg: u32) -> Option<u32> {
        let raw = self.get(selectors, keys)?;
        let c = raw.parse::<Color>().ok().or_else(|| {
            raw.split_whitespace()
                .rev()
                .find_map(|s| s.parse::<Color>().ok())
        })?;
        let blend = |v: u8, n: u32| {
            let a = u32::from(c.alpha);
            ((u32::from(v) * a + ((bg >> n) & 255) * (255 - a) + 127) / 255) << n
        };
        Some(blend(c.red, 16) | blend(c.green, 8) | blend(c.blue, 0))
    }

    fn palette(&self, dark: bool) -> Palette {
        let mut out = Palette::new();
        let paper = if dark { 0x202020 } else { 0xffffff };
        let bg = &["background-color", "background"][..];
        let fg = &["color"][..];
        let surface = self
            .color(&[".markdown-body", "body", "html"], bg, paper)
            .or_else(|| self.color(&[":root"], &["--bg-color"], paper));
        let paper = surface.unwrap_or(paper);
        let mut add = |key: &str, selectors: &[&str], fields: &[&str]| {
            if let Some(v) = self.color(selectors, fields, paper) {
                out.insert(key.to_string(), v);
            }
        };
        add("text", &["p", ".markdown-body", "body", "html"], fg);
        add("link", &["a"], fg);
        add("quote", &["blockquote"], fg);
        add("quoteBackground", &["blockquote"], bg);
        add(
            "accent",
            &["blockquote"],
            &["border-left-color", "border-left"],
        );
        add("inlineCode", &["code"], bg);
        add("codeText", &["code"], fg);
        add("codeBlock", &[".md-fences", "pre"], bg);
        add("highlight", &["mark"], bg);
        add("markText", &["mark"], fg);
        add(
            "tableHeader",
            &["table tr th", "table th", "th", "thead"],
            bg,
        );
        add(
            "tableBorder",
            &["table tr td", "table td", "td", "table tr", "table"],
            &["border-color", "border", "border-top"],
        );
        add(
            "tableStripe",
            &["table tr:nth-child(2n)", "table tr:nth-child(even)"],
            bg,
        );
        for i in 1..=6 {
            add(&format!("heading{i}"), &[&format!("h{i}")], fg);
        }
        if let Some(color) = surface {
            out.insert("background".into(), color);
        }
        if let Some(v) = out.get("link").copied() {
            out.entry("accent".into()).or_insert(v);
        }
        if let Some(v) = out
            .get("text")
            .copied()
            .or_else(|| self.color(&[":root"], &["--text-color"], paper))
        {
            out.insert("text".into(), v);
            out.insert("heading".into(), v);
            out.entry("background".into()).or_insert(paper);
        }
        out
    }
}

fn pixels(v: &str, base: f32) -> Option<f32> {
    let (n, unit) = if let Some(v) = v.strip_suffix("px") {
        (v, 1.)
    } else if let Some(v) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) {
        (v, base)
    } else if let Some(v) = v.strip_suffix('%') {
        (v, base / 100.)
    } else {
        (v, base)
    };
    let px = n.parse::<f32>().ok()? * unit;
    (px.is_finite() && px > 0.).then_some(px)
}

pub(super) fn load(path: &Path, text: &str) -> Result<(Import, Palette, Palette)> {
    let stem = path.file_stem().and_then(|n| n.to_str()).unwrap_or("CSS");
    let name = stem.strip_suffix("-dark").unwrap_or(stem);
    let dark = name != stem;
    ensure!(
        !name.trim().is_empty() && !name.contains(char::is_control),
        tr("主题名称无效")
    );
    let mut assets = super::assets::Bundle::default();
    let text = assets.stylesheet(path, text)?;
    let sheet = Rules::parse(&text, dark)?;
    let primary = sheet.palette(dark);
    let mut config = Import {
        name: name.chars().take(36).collect(),
        ..Default::default()
    };
    let font = sheet
        .get(&[".markdown-body", "body", "html"], &["font-size"])
        .and_then(|v| pixels(&v, 16.))
        .filter(|v| (12.0..=24.0).contains(v));
    config.font_size = font.map(|v| v.round() as u8);
    let base = font.unwrap_or(16.);
    config.line_height = sheet
        .get(&["p", ".markdown-body", "body"], &["line-height"])
        .and_then(|s| pixels(&s, base))
        .map(|n| (100. * n / base).round().clamp(135., 200.) as u8);
    config.mono = sheet.get(&["pre code", "pre", ".md-fences", "code"], &["font-family"]);
    config.font_family = sheet.get(&[".markdown-body", "body", "html"], &["font-family"]);
    for (i, scale) in config.scales.iter_mut().enumerate() {
        if let Some(n) = sheet
            .get(&[&format!("h{}", i + 1)], &["font-size"])
            .and_then(|v| pixels(&v, base))
        {
            *scale = (n * 100. / base).round().clamp(80., 240.) as u16;
        }
    }
    ensure!(
        !primary.is_empty()
            || font.is_some()
            || config.mono.is_some()
            || config.font_family.is_some()
            || config.line_height.is_some()
            || config.scales != [0; 6],
        tr("未找到支持的 Markdown 正文样式")
    );
    // Only the exact sibling pair is eligible, never a path supplied by CSS.
    let sibling = path.with_file_name(if dark {
        format!("{name}.css")
    } else {
        format!("{name}-dark.css")
    });
    let other = if sibling.is_file() && !sibling.is_symlink() {
        let other_text = assets.stylesheet(&sibling, &super::read(&sibling, 512 * 1024)?)?;
        let other = Rules::parse(&other_text, !dark)?.palette(!dark);
        ensure!(!other.is_empty(), tr("配套主题中没有可用的配色"));
        other
    } else if text.contains("prefers-color-scheme") {
        let alternate = Rules::parse(&text, !dark)?.palette(!dark);
        if alternate.is_empty() {
            primary.clone()
        } else {
            alternate
        }
    } else {
        primary.clone()
    };
    config.assets = assets;
    let (light, dark) = if dark {
        (other, primary)
    } else {
        (primary, other)
    };
    Ok((config, light, dark))
}

#[cfg(test)]
mod tests {
    use super::load;
    #[test]
    fn alula_theme_css_pair_from_dark_and_variables() {
        let dir = tempfile::tempdir().unwrap();
        let light = dir.path().join("a.css");
        let dark = dir.path().join("a-dark.css");
        std::fs::write(&light,"html{font-size:16px} :root{--green:#2c7;--body:var(--green)} #write p{color:var(--body)} #write code{color:#ab3512} .sidebar a{color:red} @media print{p{color:#aaa}}").unwrap();
        let css = "body{background:hsl(0, 0%, 10%);color:#eee;} h1{font-size:2.2rem} h2,h3{color:rgb(100,170,230)} blockquote{background-color:rgba(66,185,131,.1);border-left:4px solid #42b983} table tr:nth-child(2n), thead{background-color:hsl(0,0%,10%)}";
        let (config, day, night) = load(&dark, css).unwrap();
        assert_eq!(config.scales[0], 220);
        assert_eq!(day["text"], 0x22cc77);
        assert_eq!(day["codeText"], 0xab3512);
        assert!(!day.contains_key("link"));
        assert_eq!(night["heading2"], 0x64aae6);
        assert_eq!(night["tableHeader"], night["tableStripe"]);
        assert_eq!(night["accent"], 0x42b983);
        assert_ne!(night["quoteBackground"], 0x42b983);
        assert_ne!(night["quoteBackground"], night["background"]);
    }

    #[test]
    fn alula_theme_css_document_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paper.css");
        for scope in [".markdown-body", ".markdown", "article", "body"] {
            let css = format!(
                r#"
                {scope} {{ --ink: #123456; color: var(--ink); max-width: 810px; font-size: 18px }}
                {scope} h1 {{ font-size: 2em }}
                {scope} a {{ color: #057 }}
                {scope} table th {{ background-color: #eef }}
                .markdown-body-extra a, .sidebar a {{ color: #f00 }}
            "#
            );
            let (config, light, dark) = load(&path, &css).unwrap();
            assert_eq!(config.font_size, Some(18));
            assert_eq!(config.scales[0], 200);
            assert_eq!(light["text"], 0x123456);
            assert_eq!(light["link"], 0x005577);
            assert_eq!(light["tableHeader"], 0xeeeeff);
            assert_eq!(light, dark);
        }
    }

    #[test]
    fn alula_theme_css_no_external_resources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solo.css");
        for bad in [
            "@import 'vue.css';",
            "body{background:url(private.png)}",
            ":root{--a:var(--a)} a{color:var(--a)}",
            "#write {width:900px; max-width:1200px; padding:30px}",
            "not a theme",
        ] {
            assert!(load(&path, bad).is_err());
        }
        let (_, light, dark) = load(&path, "a{color:var(--missing,#39c)}").unwrap();
        assert_eq!(light["link"], 0x3399cc);
        assert_eq!(light, dark);
    }
}

#[test]
fn alula_theme_css_cascade_and_media() {
    let dir = tempfile::tempdir().unwrap();
    let text = r#"
      :root { --ink:#153153; --accent:#e65100; }
      @layer prose {
        html body .markdown-body { color:var(--ink); }
        .markdown-body > :is(h1, h2) {color: var(--accent);}
        #write { & > a {color:#154671 !important;} }
        #write a {color:red}
        #write blockquote {border-left: 3px solid var(--accent, #000)}
        .markdown-body table > thead > tr > th { background-color:#abc }
      }
      @media (prefers-color-scheme: dark) { :root {--ink:#ccc} }
      @media print { body {color:red} }
    "#;
    let (_, day, night) = load(&dir.path().join("darkness.css"), text).unwrap();
    assert_eq!(day["text"], 0x153153);
    assert_eq!(night["text"], 0xcccccc);
    assert_eq!(day["link"], 0x154671);
    assert_eq!(day["accent"], 0xe65100);
    assert_eq!(day["heading2"], 0xe65100);
    assert_eq!(day["tableHeader"], 0xaabbcc);
}
