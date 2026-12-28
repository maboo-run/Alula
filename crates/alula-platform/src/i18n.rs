//! Application-wide locale, shared by UI and worker threads. Only pass application
//! literals or static catalog labels to tr, never rendered text or user values.
mod en;
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn tr(source: &str) -> &str {
    if english() {
        en::lookup(source).unwrap_or(source)
    } else {
        source
    }
}

/// Keep both format strings literal so rustc checks the arguments in both languages.
#[macro_export]
macro_rules! tf {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::english() { format!($en $(, $arg)*) } else { format!($zh $(, $arg)*) }
    };
}

#[cfg(feature = "desktop")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "String")]
pub enum UiLanguage {
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "system")]
    System,
}

#[cfg(feature = "desktop")]
impl From<String> for UiLanguage {
    fn from(value: String) -> Self {
        Self::from_tag(&value)
    }
}

#[cfg(feature = "desktop")]
impl UiLanguage {
    // Accept regional, script and POSIX locale variants. Unknown saved
    // preferences follow the system, unknown system locales use English.
    fn from_tag(tag: &str) -> Self {
        let base = tag
            .trim()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or_default();
        if base.eq_ignore_ascii_case("zh") {
            Self::Chinese
        } else if base.eq_ignore_ascii_case("en") {
            Self::English
        } else {
            Self::System
        }
    }

    pub fn resolve(self, system: &str) -> Self {
        match self {
            Self::System if Self::from_tag(system) == Self::Chinese => Self::Chinese,
            Self::System => Self::English,
            choice => choice,
        }
    }

    pub fn apply(self) -> &'static str {
        let choice = if self == Self::System {
            self.resolve(&system_locale())
        } else {
            self
        };
        ENGLISH.store(choice == Self::English, Ordering::Relaxed);
        if choice == Self::English {
            "en"
        } else {
            "zh-CN"
        }
    }
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
fn system_locale() -> String {
    unsafe extern "C" {
        fn alula_prefers_chinese() -> bool;
    }
    // SAFETY: reads Foundation preferences without retaining any Objective-C objects.
    if unsafe { alula_prefers_chinese() } {
        "zh"
    } else {
        "en"
    }
    .into()
}

#[cfg(all(feature = "desktop", windows))]
fn system_locale() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: no parameters. The low ten bits encode the primary language.
    if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 4 {
        "zh"
    } else {
        "en"
    }
    .into()
}

#[cfg(all(feature = "desktop", not(any(windows, target_os = "macos"))))]
fn system_locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.trim().is_empty())
        .unwrap_or_default()
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::UiLanguage::*;

    #[test]
    fn locale_variants_and_override() {
        assert_eq!(
            serde_json::from_str::<super::UiLanguage>(r#""en-GB""#).unwrap(),
            English
        );
        assert_eq!(
            serde_json::from_str::<super::UiLanguage>(r#""zh_Hans""#).unwrap(),
            Chinese
        );
        for tag in ["zh", "ZH_hans_CN", "zh-TW", "zh_CN.UTF-8", "zh-Hant-HK"] {
            assert_eq!(System.resolve(tag), Chinese);
            assert_eq!(English.resolve(tag), English);
        }
        for tag in ["en", "en-US", "EN_gb", "fr", "C.UTF-8", "zhx", ""] {
            assert_eq!(System.resolve(tag), English);
            assert_eq!(Chinese.resolve(tag), Chinese);
        }
    }

    #[test]
    fn language_preference_round_trips_without_changing_tools() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::SettingsStore::new(dir.path().join("settings.json"));
        for json in [
            r#"{"lsp_commands":{"rust":"设置/语言"}}"#,
            r#"{"ui_language":"unknown","lsp_commands":{"rust":"设置/语言"}}"#,
        ] {
            std::fs::write(store.path(), json).unwrap();
            let mut settings = store.load().unwrap();
            assert_eq!(settings.ui_language, System);
            for choice in [English, Chinese, System] {
                settings.ui_language = choice;
                store.save(&settings).unwrap();
                let saved = store.load().unwrap();
                assert_eq!(saved.ui_language, choice);
                assert_eq!(saved.lsp_commands["rust"], "设置/语言");
            }
        }
    }
}

#[cfg(test)]
#[test]
fn static_catalog_is_complete_and_searchable() {
    // A missing or misplaced key would silently fall back to Chinese.
    for &(source, translation) in en::LABELS {
        assert_eq!(en::lookup(source), Some(translation), "{source}");
        assert!(
            !translation.trim().is_empty()
                && !translation.chars().any(|c| ('一'..='龥').contains(&c)),
            "{source}"
        );
    }
    assert!(en::LABELS.windows(2).all(|w| w[0].0 < w[1].0));
    assert_eq!(en::lookup("unknown"), None);
}
