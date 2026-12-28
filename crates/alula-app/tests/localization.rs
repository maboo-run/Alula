//! Run in a separate binary because the UI locale is process-wide.
use alula_platform::i18n::{UiLanguage, tr};
use regex::Regex;
use std::path::Path;

#[test]
fn translated_literals_and_format_arguments() {
    UiLanguage::English.apply();
    let labels = Regex::new(r#"\btr\(\s*("(?:[^"\\]|\\.)*")"#).unwrap();
    let formats = Regex::new(r#"\btf!\(\s*"([^"]*)"\s*,\s*"([^"]*)""#).unwrap();
    let args = Regex::new(r"\{[^}]*\}").unwrap();
    let placeholders = |text: &str| {
        let mut found = args
            .find_iter(text)
            .map(|m| m.as_str().to_string())
            .collect::<Vec<_>>();
        found.sort();
        found
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut pending = vec![];
    for package in ["alula-app", "alula-code", "alula-core", "alula-platform"] {
        pending.push(root.join(package).join("src"));
    }
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for pair in labels.captures_iter(&source) {
                let key: String = serde_json::from_str(&pair[1]).unwrap();
                assert_ne!(tr(&key), key, "missing translation in {path:?}");
            }
            for pair in formats.captures_iter(&source) {
                assert_eq!(
                    placeholders(&pair[1]),
                    placeholders(&pair[2]),
                    "{path:?}: {}",
                    &pair[1]
                );
            }
        }
    }
}
