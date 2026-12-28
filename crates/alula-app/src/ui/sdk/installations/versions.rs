//! Display metadata only. Preserve the selected SDK and the paths used by navigation.
use alula_code::navigation::sdk::{Installation, metadata_root, python_minor};
use regex::Regex;
use std::{fs, path::Path, sync::LazyLock};

fn read(root: &Path, file: &str) -> Option<String> {
    alula_code::read_text(root, Path::new(file), 64 * 1024).ok()
}

fn property<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"'))
    })
}

fn define<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        if words.next()? != "#define" || words.next()? != key {
            return None;
        }
        Some(words.next()?.trim_matches('"'))
    })
}

fn numeric(value: &str) -> Option<String> {
    (value.len() <= 24
        && value.contains('.')
        && value
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit())))
    .then(|| value.to_owned())
}

pub(super) fn installed(sdk: &Installation) -> Option<String> {
    if let Some(minor) = sdk.pinned_python_minor()
        && !sdk.root.join("pyvenv.cfg").is_file()
    {
        return python_headers(&sdk.root, Some(minor)).or_else(|| Some(format!("3.{minor}")));
    }
    version(sdk.kind.key(), &sdk.root)
}

pub(super) fn version(key: &str, root: &Path) -> Option<String> {
    let tools: &[&str] = match key {
        "python" => return python(root),
        "go" => &["go"],
        "node" => &["node"],
        "php" => &["php"],
        "java" => &["javac", "java"],
        "rust" => &["rustc"],
        "c" => &["clang", "gcc", "cc"],
        _ => return None,
    };
    tools
        .iter()
        .find_map(|tool| metadata_root(root, tool))
        .filter(|real| real != root)
        .and_then(|real| metadata(key, &real))
        .or_else(|| metadata(key, root))
}

fn metadata(key: &str, root: &Path) -> Option<String> {
    match key {
        "go" => {
            static GO: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"^go([0-9]+\.[0-9]+(?:\.[0-9]+|(?:rc|beta)[0-9]+)?)$").unwrap()
            });
            let text = read(root, "VERSION")?;
            let line = text.lines().next()?.trim();
            let version = GO.captures(line)?.get(1)?.as_str();
            (version.len() <= 24).then(|| version.to_owned())
        }
        "java" => {
            let file = read(root, "release")?;
            java(
                property(&file, "JAVA_VERSION")
                    .or_else(|| property(&file, "JAVA_RUNTIME_VERSION"))?,
            )
        }
        "node" => {
            let header = read(root, "include/node/node_version.h")?;
            let component = |key| define(&header, key)?.parse::<u32>().ok();
            Some(format!(
                "{}.{}.{}",
                component("NODE_MAJOR_VERSION")?,
                component("NODE_MINOR_VERSION")?,
                component("NODE_PATCH_VERSION")?
            ))
        }
        "php" => numeric(define(
            &read(root, "include/php/main/php_version.h")?,
            "PHP_VERSION",
        )?),
        "rust" => rust(root),
        "c" => c_sdk(root),
        _ => None,
    }
}

fn java(value: &str) -> Option<String> {
    static JDK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9]+(?:\.[0-9]+){0,3}(?:-ea)?)(?:\+[0-9]+(?:-LTS)?)?$").unwrap()
    });
    if value.len() > 40 {
        return None;
    }
    if let Some((major, update)) = value.strip_prefix("1.").and_then(|v| v.split_once(".0_")) {
        return Some(format!(
            "{}u{}",
            major.parse::<u8>().ok()?,
            update.parse::<u32>().ok()?
        ));
    }
    let number = JDK.captures(value)?.get(1)?.as_str();
    (number.len() <= 24).then(|| number.to_owned())
}

fn rust(root: &Path) -> Option<String> {
    // Rustup's manifest includes every target and component. Only the rustc
    // section refers to this toolchain's compiler.
    let file = Path::new("lib/rustlib/multirust-channel-manifest.toml");
    if let Ok(data) = alula_code::read_text(root, file, 2 * 1024 * 1024)
        && let Some((_, section)) = data.split_once("[pkg.rustc]")
        && let Some(raw) = property(section.split('[').next()?, "version")
        && let Some(tag) = raw.split_whitespace().next()
        && let Some(value) = numeric(
            tag.strip_suffix("-nightly")
                .or_else(|| tag.strip_suffix("-beta"))
                .unwrap_or(tag),
        )
    {
        return Some(value);
    }
    let name = root.file_name()?.to_str()?;
    numeric(name.split('-').next()?)
}

fn c_sdk(root: &Path) -> Option<String> {
    if let Some(text) = read(root, "SDKSettings.json")
        && let Ok(data) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(version) = data
            .get("Version")
            .and_then(|v| v.as_str())
            .and_then(numeric)
    {
        return Some(
            if data["CanonicalName"]
                .as_str()
                .is_some_and(|name| name.starts_with("macosx"))
            {
                format!("macOS {version}")
            } else {
                version
            },
        );
    }
    let header = read(root, "include/clang/Basic/Version.inc")?;
    numeric(define(&header, "CLANG_VERSION_STRING")?).map(|v| format!("Clang {v}"))
}

fn python(root: &Path) -> Option<String> {
    // A virtual environment owns its Python version even if bin/python
    // points to a different installation outside the project.
    if root.join("pyvenv.cfg").is_file() {
        let cfg = read(root, "pyvenv.cfg")?;
        if let Some(version) = property(&cfg, "version").and_then(numeric) {
            return Some(version);
        }
        let info = property(&cfg, "version_info")?;
        return numeric(info.strip_suffix(".final.0").unwrap_or(info));
    }
    for tool in ["python3", "python"] {
        if let Some(real) = metadata_root(root, tool)
            && real != root
            && let Some(version) = python_headers(&real, None)
        {
            return Some(version);
        }
    }
    // With no default binary, a Homebrew prefix may contain several
    // versioned interpreters. Show those together without changing selection.
    let mut versions = Vec::new();
    if let Ok(entries) = fs::read_dir(root.join("bin")) {
        for entry in entries.take(4096).flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(minor) = python_minor(name) else {
                continue;
            };
            if let Some(base) = metadata_root(root, name)
                && let Some(value) = python_headers(&base, Some(minor))
            {
                versions.push((minor, value));
            }
        }
    }
    if versions.is_empty() {
        return python_headers(root, None);
    }
    versions.sort_unstable_by_key(|v| std::cmp::Reverse(v.0));
    versions.dedup_by_key(|v| v.0);
    Some(
        versions
            .into_iter()
            .map(|(_, v)| v)
            .collect::<Vec<_>>()
            .join(" / "),
    )
}

fn python_headers(root: &Path, minor: Option<u8>) -> Option<String> {
    let from_header = |path: &str| {
        let text = read(root, path)?;
        numeric(define(&text, "PY_VERSION")?)
    };
    if let Some(minor) = minor {
        return from_header(&format!("include/python3.{minor}/patchlevel.h"))
            .filter(|s| s.starts_with(&format!("3.{minor}.")));
    }
    if let Some(value) = from_header("include/patchlevel.h") {
        return Some(value);
    }
    let mut headers = fs::read_dir(root.join("include"))
        .ok()?
        .take(1024)
        .flatten()
        .filter_map(|entry| python_minor(entry.file_name().to_str()?));
    let only = headers.next()?;
    if headers.next().is_some() {
        return None;
    }
    python_headers(root, Some(only))
}
