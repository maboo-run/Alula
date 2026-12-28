//! Keep exact source bytes separate from the flattened CSS used by native views.
use super::{
    SettingsStore,
    fonts::{self, Fonts},
    rules,
};
use crate::ui::live_markdown::figures::remote;
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use reqwest::Url;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

const MARKER: &str = ".alula-theme.json";
const CSS_LIMIT: usize = 2 * 1024 * 1024;
const BUDGET: usize = 48 * 1024 * 1024;
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)url\(\s*["']?([^"')]+?)["']?\s*\)"#).unwrap());
static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^@import\s+(?:url\(\s*)?["']?([^"')\s;]+)["']?\s*\)?\s*([^;]*);"#).unwrap()
});

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Manifest {
    theme: String,
    files: Vec<PathBuf>,
    fonts: Vec<PathBuf>,
    #[serde(default)]
    font_hashes: BTreeMap<PathBuf, [u8; 32]>,
}

struct FontRequest {
    root: PathBuf,
    dir: PathBuf,
    alias: String,
    sources: Vec<String>,
    web: Option<Url>,
}

#[derive(Default)]
pub(super) struct Bundle {
    files: BTreeMap<PathBuf, Vec<u8>>,
    visited: BTreeSet<PathBuf>,
    font_files: BTreeSet<PathBuf>,
    pub fonts: Fonts,
    requests: Vec<FontRequest>,
    pub warnings: BTreeSet<String>,
    budget: usize,
}

fn relative(root: &Path, dir: &Path, raw: &str) -> Option<PathBuf> {
    let raw = percent_encoding::percent_decode_str(raw.split(['?', '#']).next()?)
        .decode_utf8()
        .ok()?;
    if raw.contains([':', '\\']) || Path::new(raw.as_ref()).is_absolute() {
        return None;
    }
    let mut full = dir.to_owned();
    for part in Path::new(raw.as_ref()).components() {
        match part {
            Component::Normal(n) => {
                full.push(n);
                if full.is_symlink() {
                    return None;
                }
            }
            Component::CurDir => {}
            Component::ParentDir if full != root => {
                full.pop();
            }
            _ => return None,
        }
    }
    let path = full.strip_prefix(root).ok()?;
    if !full.is_file() || path.starts_with(".alula") {
        return None;
    }
    Some(path.to_owned())
}
// Reopen the checked relative path at use time. File selection, parsing and
// the consent dialog can be separated by many seconds.
pub(super) use alula_code::read_file_bytes as local;

impl Bundle {
    fn insert(&mut self, key: PathBuf, data: Vec<u8>) -> Result<()> {
        ensure!(
            self.budget + data.len() <= BUDGET && self.files.len() < 96,
            tr("主题资源超出限制")
        );
        self.budget += data.len();
        self.files.insert(key, data);
        Ok(())
    }

    pub fn stylesheet(&mut self, path: &Path, text: &str) -> Result<String> {
        let root = path.parent().context(tr("缺少主题目录"))?.canonicalize()?;
        self.visited.clear();
        self.expand(
            &root,
            PathBuf::from(path.file_name().context(tr("缺少文件名"))?),
            text,
            0,
        )
    }

    fn expand(&mut self, root: &Path, rel: PathBuf, text: &str, depth: usize) -> Result<String> {
        if !self.visited.insert(rel.clone()) {
            return Ok(String::new());
        }
        ensure!(
            depth <= 8 && self.visited.len() <= 32,
            tr("主题依赖层级或文件过多")
        );
        if !self.files.contains_key(&rel) {
            self.insert(rel.clone(), text.as_bytes().to_vec())?;
        }
        let dir = root.join(rel.parent().unwrap_or(Path::new("")));
        // Export directives can contain semicolons inside quoted URLs.
        // Otherwise error recovery can swallow the following :root selector.
        static EXPORT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?im)^[ \t]*@include-when-export\s+url\([^\r\n]*?\)\s*;").unwrap()
        });
        let cleaned = EXPORT.replace_all(text, "");
        let text = cleaned.as_ref();
        let parsed = rules::tree(text)?;
        let mut out = String::new();
        let mut offset = 0;
        for node in parsed.root_node().named_children(&mut parsed.walk()) {
            let raw = &text[node.byte_range()];
            if node.kind() == "import_statement" {
                out.push_str(&text[offset..node.start_byte()]);
                offset = node.end_byte();
                if let Some(caps) = IMPORT.captures(raw) {
                    let url = &caps[1];
                    if let Some(child) = relative(root, &dir, url)
                        .filter(|p| p.extension().is_some_and(|s| s.eq_ignore_ascii_case("css")))
                    {
                        let source = String::from_utf8(local(root, &child, 512 * 1024)?)?;
                        let expanded = self.expand(root, child, &source, depth + 1)?;
                        let query = caps[2].trim();
                        if query.is_empty() {
                            out.push_str(&expanded);
                        } else {
                            out.push_str(&format!("@media {query}{{{expanded}}}"));
                        }
                        ensure!(out.len() <= CSS_LIMIT, tr("主题样式过大"));
                    } else {
                        let message = if url.contains(':') || url.starts_with("//") {
                            tr("未加载外部样式表").to_owned()
                        } else {
                            tf!(
                                "缺少或无法读取 {}",
                                "Missing or unreadable: {}",
                                url.chars().take(60).collect::<String>()
                            )
                        };
                        self.warnings.insert(message);
                    }
                }
            } else if node.kind() == "at_rule" && raw.starts_with("@font-face") {
                let mut alias = None;
                let mut urls = vec![];
                if let Some(block) = node
                    .named_children(&mut node.walk())
                    .find(|n| n.kind() == "block")
                {
                    for item in block
                        .named_children(&mut block.walk())
                        .filter(|n| n.kind() == "declaration")
                    {
                        if let Some((key, v)) = text[item.byte_range()].split_once(':') {
                            let value = v.trim_end_matches(';').trim();
                            match key.trim() {
                                "font-family" => alias = Some(value.trim_matches(['\'', '"'])),
                                "src" => {
                                    urls.extend(URL.captures_iter(value).map(|c| c[1].to_owned()))
                                }
                                _ => {}
                            }
                        }
                    }
                }
                if let Some(alias) = alias.filter(|name| {
                    !name.is_empty() && name.len() <= 128 && !name.contains(char::is_control)
                }) && !urls.is_empty()
                {
                    ensure!(
                        self.requests.len() < 64 && urls.len() <= 12,
                        tr("主题引用的字体过多")
                    );
                    let web = urls.iter().find_map(|url| remote::font_url(url));
                    urls.retain(|u| {
                        u.starts_with("data:")
                            || (!u.contains(':') && !u.starts_with('/') && u.len() <= 1024)
                    });
                    if !urls.is_empty() || web.is_some() {
                        self.requests.push(FontRequest {
                            root: root.to_owned(),
                            dir: dir.clone(),
                            alias: alias.to_owned(),
                            sources: urls,
                            web,
                        });
                    } else {
                        self.warnings
                            .insert(tr("部分字体来源不支持，已使用备用字体").into());
                    }
                }
            }
        }
        out.push_str(&text[offset..]);
        ensure!(out.len() <= CSS_LIMIT, tr("主题样式过大"));
        Ok(out)
    }

    pub fn has_local_fonts(&self) -> bool {
        self.requests.iter().any(|r| !r.sources.is_empty())
    }
    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.requests
            .iter()
            .filter_map(|r| r.web.as_ref()?.domain())
    }

    pub async fn load_fonts(&mut self, allow_local: bool, remaining_downloads: &mut usize) {
        for request in std::mem::take(&mut self.requests) {
            if allow_local
                && request.sources.iter().any(|url| {
                    self.local_font(&request.root, &request.dir, &request.alias, url)
                        .is_ok()
                })
            {
                continue;
            }
            if *remaining_downloads > 0
                && let Some(url) = request.web
            {
                *remaining_downloads -= 1;
                if remote::theme_font(url)
                    .await
                    .and_then(|data| self.cache_font(&request.alias, data))
                    .is_ok()
                {
                    continue;
                }
            }
            self.warnings
                .insert(tr("部分主题字体未加载，已使用备用字体").into());
        }
    }

    fn local_font(&mut self, root: &Path, dir: &Path, alias: &str, url: &str) -> Result<()> {
        if url.starts_with("data:") {
            use base64::Engine;
            let (_, raw) = url.split_once(";base64,").context(tr("字体编码无效"))?;
            return self.cache_font(
                alias,
                base64::engine::general_purpose::STANDARD.decode(raw)?,
            );
        }
        let key = relative(root, dir, url).context(tr("字体文件不存在"))?;
        ensure!(
            matches!(
                key.extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
                "otf" | "ttf" | "woff" | "woff2"
            ),
            tr("不支持的字体格式")
        );
        if self.font_files.contains(&key) {
            return self.fonts.alias(alias, &self.files[&key]);
        }
        let data = local(root, &key, fonts::LIMIT)?;
        self.store_font(alias, key, data)
    }

    fn store_font(&mut self, alias: &str, key: PathBuf, data: Vec<u8>) -> Result<()> {
        ensure!(
            self.budget + data.len() <= BUDGET && self.files.len() < 96,
            tr("主题资源超出限制")
        );
        self.fonts.add(alias, &data)?;
        self.insert(key.clone(), data)?;
        self.font_files.insert(key);
        Ok(())
    }

    pub fn cache_font(&mut self, alias: &str, data: Vec<u8>) -> Result<()> {
        let key = PathBuf::from(format!(".alula/{}.font", self.font_files.len()));
        self.store_font(alias, key, data)
    }

    pub fn stage(&mut self, root: &Path, name: &str) -> Result<tempfile::TempDir> {
        ensure!(!root.is_symlink(), tr("主题目录不可为符号链接"));
        fs::create_dir_all(root)?;
        let prefix: String = name
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            .take(32)
            .collect();
        let dir = tempfile::Builder::new()
            .prefix(&format!("{prefix}-"))
            .tempdir_in(root)?;
        let manifest = Manifest {
            theme: name.to_owned(),
            files: self.files.keys().cloned().collect(),
            fonts: self.font_files.iter().cloned().collect(),
            font_hashes: self
                .font_files
                .iter()
                .map(|file| (file.clone(), Sha256::digest(&self.files[file]).into()))
                .collect(),
        };
        for (rel, data) in std::mem::take(&mut self.files) {
            let path = dir.path().join(rel);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::File::create_new(path)?.write_all(&data)?;
        }
        serde_json::to_writer(fs::File::create_new(dir.path().join(MARKER))?, &manifest)?;
        Ok(dir)
    }
}

fn managed(store: &SettingsStore, name: &str, id: &str) -> Result<(PathBuf, Manifest)> {
    let root = store.themes_dir();
    ensure!(
        !root.is_symlink() && Path::new(id).file_name().is_some_and(|v| v == id),
        tr("无效主题目录")
    );
    let dir = root.join(id);
    ensure!(!dir.is_symlink(), tr("无效主题目录"));
    let m: Manifest = serde_json::from_slice(&local(&dir, Path::new(MARKER), 256 * 1024)?)?;
    ensure!(
        m.theme == name && m.files.len() <= 96 && m.fonts.len() <= 96,
        tr("主题目录不匹配")
    );
    ensure!(
        m.fonts.iter().all(|file| m.files.contains(file)),
        tr("字体不在主题清单内")
    );
    for rel in &m.files {
        let ext = rel
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        ensure!(
            matches!(ext.as_str(), "css" | "otf" | "ttf" | "woff" | "woff2")
                || (rel.starts_with(".alula") && ext == "font"),
            tr("无效的主题资源类型")
        );
        ensure!(
            !rel.as_os_str().is_empty()
                && rel.components().all(|c| matches!(c, Component::Normal(_))),
            tr("无效主题文件名")
        );
        let mut current = dir.clone();
        for part in rel {
            current.push(part);
            ensure!(!current.is_symlink(), tr("主题文件不可为符号链接"));
        }
    }
    Ok((dir, m))
}

pub(super) fn restore(store: &SettingsStore, name: &str, id: &str, w: &gpui::Window) -> Result<()> {
    let (dir, m) = managed(store, name, id)?;
    let mut fonts = Fonts::default();
    let mut remaining = BUDGET;
    for path in m.fonts {
        let hash = m
            .font_hashes
            .get(&path)
            .context(tr("旧版字体需要重新导入"))?;
        let data = local(&dir, &path, fonts::LIMIT.min(remaining))?;
        remaining -= data.len();
        ensure!(
            <[u8; 32]>::from(Sha256::digest(&data)) == *hash,
            tr("主题字体已更改")
        );
        fonts.add("", &data)?;
    }
    fonts.register(w);
    Ok(())
}

pub(super) fn remove(store: &SettingsStore, name: &str, id: &str) -> Result<()> {
    let (dir, m) = managed(store, name, id)?;
    for rel in m.files {
        let path = dir.join(&rel);
        if path.try_exists()? {
            fs::remove_file(path)?;
        }
        for parent in rel
            .ancestors()
            .skip(1)
            .take_while(|p| !p.as_os_str().is_empty())
        {
            if fs::remove_dir(dir.join(parent)).is_err() {
                break;
            }
        }
    }
    fs::remove_file(dir.join(MARKER))?;
    if let Err(e) = fs::remove_dir(dir)
        && e.kind() != std::io::ErrorKind::DirectoryNotEmpty
    {
        return Err(e.into());
    }
    Ok(())
}

#[test]
fn alula_theme_assets_confined() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("source");
    fs::create_dir(&root).unwrap();
    fs::write(d.path().join("outside.css"), "body {color:red}").unwrap();
    fs::write(
        root.join("inside.css"),
        "@import 'main.css'; a{color:green}",
    )
    .unwrap();
    let path = root.join("main.css");
    let text = "@import '../outside.css'; @import 'inside.css'; body{color:black}";
    fs::write(&path, text).unwrap();
    let mut bundle = Bundle::default();
    let expanded = bundle.stylesheet(&path, text).unwrap();
    assert!(!expanded.contains("red"));
    assert_eq!(expanded.matches("green").count(), 1);
    let store = SettingsStore::new(d.path().join("settings.json"));
    let dir = bundle.stage(&store.themes_dir(), "main").unwrap();
    let id = dir.path().file_name().unwrap().to_str().unwrap();
    assert!(remove(&store, "main", "../source").is_err());
    assert!(remove(&store, "wrong", id).is_err());
    let note = dir.path().join("other.txt");
    fs::write(&note, "not part of the theme").unwrap();
    remove(&store, "main", id).unwrap();
    assert!(note.exists() && path.exists());
    assert!(!dir.path().join("main.css").exists());
}

#[test]
fn alula_theme_resource_policy() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("styles");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("prose.css"), "body{color: #237}").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&nested, dir.path().join("alias")).unwrap();
        symlink(nested.join("prose.css"), dir.path().join("sheet.css")).unwrap();
        for path in ["alias/prose.css", "sheet.css"] {
            assert!(local(dir.path(), Path::new(path), 1024).is_err());
        }
    }
    for path in [
        "../prose.css",
        "styles",
        "styles/prose.css/.",
        "styles/prose.css/",
    ] {
        assert!(local(dir.path(), Path::new(path), 1024).is_err());
    }
    let css = Path::new("styles/prose.css");
    assert!(local(dir.path(), css, 2).is_err());
    assert_eq!(local(dir.path(), css, 1024).unwrap(), b"body{color: #237}");
    let mut bundle = Bundle::default();
    bundle
        .stylesheet(
            &dir.path().join("safe.css"),
            r#"
        @import 'https://styles.example.org/other.css';
        @font-face { font-family: First; src:url('https://fonts.example.org/a.woff2') }
        @font-face { font-family: Second; src:url('http://fonts.example.org/b.ttf') }
        @font-face { font-family: Third; src:url('https://intranet.local/c.ttf') }
        @font-face { font-family: Fourth; src:url('data:font/woff2;base64,AAAA') }
        body {color:#234; background:url('https://images.example.org/picture.png')}
    "#,
        )
        .unwrap();
    assert_eq!(bundle.hosts().collect::<Vec<_>>(), ["fonts.example.org"]);
    assert!(bundle.has_local_fonts());
    assert!(bundle.font_files.is_empty());
    assert_eq!(bundle.files.len(), 1);
}
