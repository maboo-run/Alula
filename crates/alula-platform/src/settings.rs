use crate::i18n::tr;
use anyhow::{Context, Result, anyhow};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct WindowPreferences {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub maximized: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Bookmark {
    #[serde(default)]
    pub note: String,
    pub root: PathBuf,
    pub path: PathBuf,
    pub row: usize,
    pub byte: usize,
    pub digest: [u8; 32],
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedView {
    Changes,
    History,
    Compare,
    #[default]
    #[serde(other)]
    Files,
}

/// Persist only locations inside a known project. Never serialize editor
/// contents, shell commands, credentials or absolute dependency paths.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct SavedProject {
    pub pinned: bool,
    pub root: PathBuf,
    pub active: Option<PathBuf>,
    pub tabs: Vec<SavedTab>,
    pub view: SavedView,
    pub bookmarks: bool,
    pub expanded_reader: bool,
    pub change: Option<PathBuf>,
    pub staged: bool,
    pub history_commit: Option<String>,
    pub compare_base: String,
    pub compare_reversed: bool,
    pub expanded: Vec<PathBuf>,
    pub filter: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct SavedTab {
    pub path: PathBuf,
    pub pinned: bool,
    pub anchor: Option<LineAnchor>,
    pub markdown_preview: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct LineAnchor {
    pub row: usize,
    pub byte: usize,
    pub digest: [u8; 32],
}

type Palette = BTreeMap<String, u32>;

/// Share saved palettes across appearances and languages. Each scope keeps
/// its own selection and its last unnamed edits when switching away.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct ColorSchemes {
    pub editor: BTreeMap<String, Palette>,
    pub terminal: BTreeMap<String, Palette>,
    pub selected: BTreeMap<String, String>,
    pub custom: BTreeMap<String, Palette>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub ui_language: crate::i18n::UiLanguage,
    pub record_recent: bool,
    pub recent_limit: usize,
    pub confirm_close: bool,
    pub restore_window: bool,
    pub auto_check_updates: bool,
    pub auto_save_seconds: u8,
    pub refresh_seconds: u16,
    pub ui_size: u8,
    pub ui_font: Option<String>,
    pub accent: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_accent: Option<u32>,
    pub compact_rows: bool,
    pub file_icons: bool,
    pub new_file_double: bool,
    pub tree_modified: bool,
    pub tree_details: bool,
    pub tree_guides: bool,
    pub compact_folders: bool,
    pub compact_deep_folders: bool,
    pub tree_indent: u8,
    pub relative_backslash: bool,
    pub absolute_backslash: bool,
    // Read the old CSS override only once to recover the underlying user preference.
    #[serde(skip_serializing)]
    pub markdown_css_width: Option<u16>,
    pub markdown_css_scales: [u16; 6],
    pub markdown_theme: u8,
    pub markdown_theme_name: Option<String>,
    pub markdown_sources: BTreeMap<String, String>,
    pub markdown_themes: BTreeMap<String, MarkdownTheme>,
    pub markdown_base: Option<MarkdownTheme>,
    pub markdown_columns: BTreeMap<String, Vec<u16>>,
    pub markdown_mono: Option<String>,
    pub markdown_font: Option<String>,
    pub markdown_measure: u8,
    pub markdown_leading: u8,
    pub markdown_numbered: bool,
    pub markdown_strict_breaks: bool,
    pub markdown_remote_images: bool,
    pub markdown_line_numbers: bool,
    pub git_line_counts: bool,
    pub git_tree_status: bool,
    pub git_staged_first: bool,
    pub git_all_branches: bool,
    pub restore_reading: bool,
    pub outline_open: bool,
    pub outline_height: f32,
    pub history_height: f32,
    pub history_open: bool,
    pub stash_height: f32,
    pub stash_open: bool,
    pub hide_line_author: bool,
    pub sticky_symbols: bool,
    pub hide_line_numbers: bool,
    pub tab_limit: usize,
    // The former wrap_tabs value could come from an older default.
    // Multi-row source tabs are an explicit opt-in for the new strip.
    #[serde(rename = "multirow_source_tabs")]
    pub wrap_tabs: bool,
    pub right_tabs: bool,
    pub right_tabs_width: f32,
    pub right_tabs_auto_hide: bool,
    pub preview_on_click: bool,
    pub full_tab_names: bool,
    pub close_tab_on_double_click: bool,
    pub tree_auto_reveal: bool,
    pub markdown_preview: bool,
    pub markdown_size: u8,
    pub markdown_wide: bool,
    pub whole_word: bool,
    pub search_clear_minutes: u32,
    pub periodic_fetch_minutes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_fetch_minutes: Option<u32>,
    pub highlight_branch_author: bool,
    pub ignore_whitespace: bool,
    pub workspace: Vec<SavedProject>,
    pub active_project: Option<PathBuf>,
    pub bookmarks: Vec<Bookmark>,
    pub recent_projects: Vec<PathBuf>,
    pub favorites: Vec<PathBuf>,
    pub theme: Theme,
    pub font_family: Option<String>,
    pub vivid_syntax: bool,
    pub terminal_font: Option<String>,
    pub terminal_size: u8,
    pub terminal_theme: Theme,
    pub colors: BTreeMap<String, Palette>,
    pub color_schemes: ColorSchemes,
    pub font_size: f32,
    pub lsp_enabled: bool,
    /// None preserves automatic selection for existing installations. An
    /// explicit empty set lets users opt in one language at a time.
    pub lsp_languages: Option<BTreeSet<String>>,
    pub lsp_timeout: u32,
    pub lsp_preload: bool,
    pub lsp_assistance: bool,
    pub lsp_memory_mib: u32,
    pub scan_file_mib: u32,
    pub lsp_file_mib: u32,
    pub lsp_commands: BTreeMap<String, String>,
    pub go_root: Option<PathBuf>,
    pub sdk_roots: BTreeMap<String, PathBuf>,
    pub go_path: Option<PathBuf>,
    pub go_mod_cache: Option<PathBuf>,
    pub git_executable: Option<PathBuf>,
    pub external_editor: Option<PathBuf>,
    pub shortcuts: BTreeMap<String, String>,
    pub window: WindowPreferences,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub ssh_sidebar_width: f32,
    pub transfer_sidebar_collapsed: bool,
    pub transfer_sidebar_width: f32,
    pub reduced_motion: bool,
    pub terminal_right: bool,
    pub hide_minimap: bool,
    pub unified_diff: bool,
    pub case_sensitive: bool,
    pub file_case_sensitive: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            record_recent: true,
            ui_language: Default::default(),
            recent_limit: 30,
            confirm_close: false,
            restore_window: false,
            auto_check_updates: false,
            auto_save_seconds: 0,
            refresh_seconds: 12,
            ui_size: 16,
            ui_font: None,
            accent: 0,
            custom_accent: None,
            compact_rows: false,
            file_icons: true,
            new_file_double: false,
            tree_modified: false,
            tree_details: false,
            tree_guides: true,
            compact_folders: false,
            compact_deep_folders: true,
            tree_indent: 14,
            relative_backslash: false,
            absolute_backslash: false,
            markdown_css_width: None,
            markdown_css_scales: [0; 6],
            markdown_theme: 0,
            markdown_theme_name: None,
            markdown_sources: BTreeMap::new(),
            markdown_themes: BTreeMap::new(),
            markdown_base: None,
            markdown_columns: BTreeMap::new(),
            markdown_mono: None,
            markdown_font: None,
            markdown_measure: 50,
            markdown_leading: 155,
            markdown_numbered: false,
            markdown_strict_breaks: true,
            markdown_remote_images: true,
            markdown_line_numbers: true,
            git_line_counts: true,
            git_tree_status: true,
            git_staged_first: false,
            git_all_branches: true,
            restore_reading: true,
            outline_open: false,
            outline_height: 245.,
            history_height: 460.,
            history_open: false,
            stash_height: 150.,
            stash_open: false,
            hide_line_author: false,
            sticky_symbols: true,
            hide_line_numbers: false,
            tab_limit: 0,
            wrap_tabs: false,
            right_tabs: false,
            right_tabs_width: 213.,
            right_tabs_auto_hide: false,
            preview_on_click: true,
            full_tab_names: false,
            close_tab_on_double_click: false,
            tree_auto_reveal: true,
            markdown_preview: true,
            markdown_size: 16,
            markdown_wide: false,
            whole_word: false,
            search_clear_minutes: 5,
            periodic_fetch_minutes: 0,
            paused_fetch_minutes: None,
            highlight_branch_author: false,
            ignore_whitespace: false,
            workspace: Vec::new(),
            active_project: None,
            recent_projects: Vec::new(),
            favorites: Vec::new(),
            bookmarks: Vec::new(),
            theme: Theme::System,
            font_family: None,
            vivid_syntax: false,
            terminal_font: None,
            terminal_size: 13,
            terminal_theme: Theme::System,
            colors: BTreeMap::new(),
            color_schemes: ColorSchemes::default(),
            font_size: 13.0,
            lsp_enabled: false,
            lsp_languages: None,
            lsp_timeout: 10,
            lsp_preload: true,
            lsp_assistance: true,
            lsp_memory_mib: 2048,
            scan_file_mib: 4,
            lsp_file_mib: 8,
            lsp_commands: BTreeMap::new(),
            go_root: None,
            sdk_roots: BTreeMap::new(),
            go_path: None,
            go_mod_cache: None,
            git_executable: None,
            external_editor: None,
            shortcuts: BTreeMap::new(),
            window: WindowPreferences::default(),
            sidebar_collapsed: false,
            sidebar_width: 284.,
            ssh_sidebar_width: 314.,
            transfer_sidebar_collapsed: false,
            transfer_sidebar_width: 284.,
            reduced_motion: false,
            terminal_right: false,
            hide_minimap: false,
            unified_diff: false,
            case_sensitive: true,
            file_case_sensitive: true,
        }
    }
}

impl Settings {
    pub const MIN_RIGHT_TABS_WIDTH: f32 = 180.;
    pub const MAX_RIGHT_TABS_WIDTH: f32 = 520.;

    pub fn set_periodic_fetch(&mut self, enabled: bool) {
        if enabled && self.periodic_fetch_minutes == 0 {
            self.periodic_fetch_minutes =
                self.paused_fetch_minutes.take().unwrap_or(5).clamp(1, 1440);
        } else if !enabled && self.periodic_fetch_minutes > 0 {
            self.paused_fetch_minutes = Some(std::mem::take(&mut self.periodic_fetch_minutes));
        }
    }

    pub fn record_project(&mut self, path: PathBuf) {
        if !self.record_recent {
            return;
        }
        self.recent_projects.retain(|previous| previous != &path);
        self.recent_projects.insert(0, path);
        self.recent_projects
            .truncate(self.recent_limit.clamp(1, 100));
    }
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn standard() -> Result<Self> {
        let path = ProjectDirs::from("", "", "Alula")
            .ok_or_else(|| anyhow!("could not find the Alula settings directory"))?
            .config_dir()
            .join("settings.json");
        if !path.exists()
            && let Some(old) = ProjectDirs::from("com", "GitWing", "GitWing")
        {
            Self::migrate_once(&old.config_dir().join("settings.json"), &path)?;
        }
        Ok(Self::new(path))
    }

    // Only the first launch may read the old location. Indexes are caches
    // and get rebuilt under Alula, never moved from the previous installation.
    fn migrate_once(old: &Path, new: &Path) -> Result<()> {
        if new.exists() || !old.is_file() || old.is_symlink() {
            return Ok(());
        }
        let directory = new.parent().context(tr("缺少 Alula 配置目录"))?;
        fs::create_dir_all(directory)?;
        for file in ["languages.json", "settings.json"] {
            let from = old.with_file_name(file);
            let to = directory.join(file);
            if !from.is_file() || from.is_symlink() || to.exists() {
                continue;
            }
            let mut copy = tempfile::NamedTempFile::new_in(directory)?;
            std::io::copy(&mut File::open(from)?, copy.as_file_mut())?;
            copy.as_file().sync_all()?;
            if let Err(e) = copy.persist_noclobber(to)
                && e.error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(e.into());
            }
        }
        Ok(())
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.path.with_file_name("themes")
    }

    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Settings> {
        match File::open(&self.path) {
            Ok(file) => {
                let mut settings: Settings = serde_json::from_reader(BufReader::new(file))
                    .with_context(|| format!("read settings from {}", self.path.display()))?;
                settings.split_markdown_colors();
                settings.migrate_markdown_theme();
                settings.scan_file_mib = settings.scan_file_mib.clamp(1, 8);
                settings.search_clear_minutes = settings.search_clear_minutes.min(1440);
                settings.right_tabs_width = settings.right_tabs_width.clamp(
                    Settings::MIN_RIGHT_TABS_WIDTH,
                    Settings::MAX_RIGHT_TABS_WIDTH,
                );
                settings.lsp_file_mib = settings.lsp_file_mib.clamp(1, 16);
                settings.periodic_fetch_minutes = settings.periodic_fetch_minutes.min(1440);
                Ok(settings)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(err) => Err(err).with_context(|| format!("open {}", self.path.display())),
        }
    }

    pub fn save(&self, settings: &Settings) -> Result<()> {
        self.load()?;
        let directory = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        {
            let mut writer = BufWriter::new(temp.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, settings)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
        temp.as_file().sync_all()?;
        temp.persist(&self.path)
            .with_context(|| format!("save settings to {}", self.path.display()))?;
        Ok(())
    }
}

/// A resolved local theme. No dependency on the original file after import.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MarkdownTheme {
    #[serde(default)]
    pub mono: Option<String>,
    pub font: Option<String>,
    pub size: u8,
    pub leading: u8,
    // Retain these two fields for older readers. Never apply a theme's layout.
    pub measure: u8,
    pub wide: bool,
    pub numbered: bool,
    pub scales: [u16; 6],
    pub light: BTreeMap<String, u32>,
    pub dark: BTreeMap<String, u32>,
}

impl MarkdownTheme {
    fn capture(p: &Settings) -> Self {
        Self {
            mono: p.markdown_mono.clone(),
            font: p.markdown_font.clone(),
            size: p.markdown_size,
            leading: p.markdown_leading,
            measure: p.markdown_measure,
            wide: p.markdown_wide,
            numbered: p.markdown_numbered,
            scales: p.markdown_css_scales,
            light: p.colors.get("markdown-light").cloned().unwrap_or_default(),
            dark: p.colors.get("markdown-dark").cloned().unwrap_or_default(),
        }
    }

    fn apply(self, p: &mut Settings) {
        p.markdown_mono = self.mono;
        p.markdown_font = self.font;
        p.markdown_size = self.size;
        p.markdown_leading = self.leading;
        p.markdown_numbered = self.numbered;
        p.markdown_css_scales = self.scales;
        if p.markdown_theme == 3 {
            p.colors.insert("markdown-light".into(), self.light);
            p.colors.insert("markdown-dark".into(), self.dark);
        } else {
            p.colors.remove("markdown-light");
            p.colors.remove("markdown-dark");
        }
    }
}

impl Settings {
    // Old versions stored Markdown source highlighting and reading themes
    // in the same map. Separate tokens before capturing a legacy theme.
    fn split_markdown_colors(&mut self) {
        for key in ["markdown-light", "markdown-dark"] {
            let Some(items) = self.colors.get_mut(key) else {
                continue;
            };
            let mut source = Palette::new();
            for name in [
                "keyword",
                "string",
                "comment",
                "number",
                "type",
                "function",
                "property",
                "variable",
                "constant",
                "foreground",
                "boolean",
                "operator",
                "punctuation",
                "punctuation.bracket",
                "string.escape",
                "variable.special",
                "tag",
                "attribute",
                "comment.doc",
            ] {
                if let Some(v) = items.remove(name) {
                    source.insert(name.into(), v);
                }
            }
            if self.markdown_theme_name.is_none()
                && let Some(v) = items.remove("background")
            {
                source.insert("background".into(), v);
            }
            if source.is_empty() {
                continue;
            }
            if items.is_empty() && self.markdown_theme_name.is_none() {
                self.colors.remove(key);
            }
            let target = self.colors.entry(format!("code-{key}")).or_default();
            for (name, value) in source {
                target.entry(name).or_insert(value);
            }
        }
    }

    fn migrate_markdown_theme(&mut self) {
        if self.markdown_css_width.take().is_some()
            && let Some(base) = &self.markdown_base
        {
            self.markdown_measure = base.measure;
            self.markdown_wide = base.wide;
        }
        if !self.markdown_themes.is_empty() {
            return;
        }
        // Older builds retained the last import even while a preset was active.
        if let Some(name) = self.markdown_theme_name.take() {
            self.markdown_themes
                .insert(name.clone(), MarkdownTheme::capture(self));
            self.markdown_css_scales = [0; 6];
            self.colors.remove("markdown-light");
            self.colors.remove("markdown-dark");
            if self.markdown_theme == 3 {
                self.markdown_theme = 0;
                self.select_markdown_theme(3, Some(&name));
            }
        }
    }

    pub fn markdown_defaults(&self) -> MarkdownTheme {
        self.markdown_base
            .clone()
            .unwrap_or_else(|| MarkdownTheme::capture(self))
    }

    // Keep manual typography edits scoped to the current theme. The three
    // built-in palettes share the user's original document preferences.
    pub fn select_markdown_theme(&mut self, preset: u8, name: Option<&str>) {
        if self.markdown_theme_name.as_deref() == name && self.markdown_theme == preset {
            return;
        }
        if let Some(current) = self.markdown_theme_name.take() {
            self.markdown_themes
                .insert(current, MarkdownTheme::capture(self));
        }
        if let Some(name) = name
            && let Some(theme) = self.markdown_themes.get(name).cloned()
        {
            if self.markdown_base.is_none() {
                self.markdown_base = Some(MarkdownTheme::capture(self));
            }
            self.markdown_theme = 3;
            self.markdown_theme_name = Some(name.to_owned());
            theme.apply(self);
        } else {
            self.markdown_theme = if preset < 3 { preset } else { 0 };
            if let Some(base) = self.markdown_base.take() {
                base.apply(self);
            }
        }
    }
}

#[cfg(test)]
mod markdown_tests {
    use super::*;
    #[test]
    fn alula_markdown_legacy_theme_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("old.json"));
        for preset in [1, 3] {
            fs::write(store.path(),format!(r#"{{"markdown_theme":{preset},"markdown_theme_name":"old","markdown_css_width":678,"markdown_size":18,"colors":{{"markdown-light":{{"text":123}}}}}}"#)).unwrap();
            let mut p = store.load().unwrap();
            assert_eq!(p.markdown_theme, preset);
            assert_eq!(p.markdown_themes.len(), 1);
            p.select_markdown_theme(3, Some("old"));
            assert_eq!(p.markdown_css_width, None);
            assert_eq!(p.colors["markdown-light"]["text"], 123);
            p.markdown_size = 21;
            p.select_markdown_theme(2, None);
            assert_eq!(p.markdown_size, 18);
            assert_eq!(p.markdown_css_width, None);
            store.save(&p).unwrap();
            let mut loaded = store.load().unwrap();
            assert_eq!(loaded, p);
            loaded.select_markdown_theme(3, Some("old"));
            assert_eq!(loaded.markdown_size, 21);
        }
    }
}

#[test]
fn alula_theme_storage_migrates_once() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("GitWing/settings.json");
    let new = dir.path().join("Alula/settings.json");
    fs::create_dir_all(old.with_file_name("indexes")).unwrap();
    fs::write(&old, r#"{"markdown_size":18}"#).unwrap();
    fs::write(old.with_file_name("languages.json"), "{}").unwrap();
    SettingsStore::migrate_once(&old, &new).unwrap();
    let store = SettingsStore::new(new.clone());
    let mut p = store.load().unwrap();
    assert_eq!(p.markdown_size, 18);
    assert_eq!(
        fs::read_to_string(new.with_file_name("languages.json")).unwrap(),
        "{}"
    );
    assert!(!new.with_file_name("indexes").exists());
    p.markdown_size = 20;
    store.save(&p).unwrap();
    SettingsStore::migrate_once(&old, &new).unwrap();
    assert_eq!(store.load().unwrap().markdown_size, 20);
    assert_eq!(SettingsStore::new(old).load().unwrap().markdown_size, 18);
}

#[test]
fn alula_markdown_saved_layout_is_global() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("settings.json"));
    let mut p = Settings {
        markdown_measure: 68,
        ..Default::default()
    };
    let mut theme = p.markdown_defaults();
    theme.measure = 50;
    theme.size = 20;
    p.markdown_themes.insert("paper".into(), theme);
    p.select_markdown_theme(3, Some("paper"));
    let mut legacy = serde_json::to_value(&p).unwrap();
    legacy["markdown_measure"] = 50.into();
    legacy["markdown_css_width"] = 1200.into();
    legacy["markdown_themes"]["paper"]["width_px"] = 1200.into();
    fs::write(store.path(), serde_json::to_vec(&legacy).unwrap()).unwrap();
    let mut loaded = store.load().unwrap();
    assert_eq!(loaded.markdown_measure, 68);
    assert_eq!(loaded.markdown_size, 20);
    loaded.markdown_wide = true;
    store.save(&loaded).unwrap();
    let mut loaded = store.load().unwrap();
    for (index, name) in [(0, None), (3, Some("paper"))] {
        loaded.select_markdown_theme(index, name);
        assert!(loaded.markdown_wide);
        assert_eq!(loaded.markdown_measure, 68);
    }
    let saved = fs::read_to_string(store.path()).unwrap();
    assert!(!saved.contains("markdown_css_width") && !saved.contains("width_px"));
}

#[test]
fn sticky_symbols_enable_for_legacy_settings_and_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("prefs.json"));
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(settings.sticky_symbols);
    settings.sticky_symbols = false;
    store.save(&settings).unwrap();
    assert!(!store.load().unwrap().sticky_symbols);
}
