//! Installed Composer PSR-4 mappings for the built-in PHP resolver.
//! Read metadata as data only. The syntax tree still has to declare the type.
use super::{Search, SourceId, check_cancel, composer_target, modules, source};
use anyhow::Result;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Autoload {
    mappings: Vec<(String, PathBuf)>,
}

impl Autoload {
    pub(super) fn read(search: &mut Search<'_>) -> Result<Self> {
        let mut map = Self::default();
        let id = search.q.source;
        let root = id.project_root();
        let relative = id
            .root()
            .strip_prefix(root)
            .unwrap_or(Path::new(""))
            .join(id.path());
        let Some(vendor) = relative
            .ancestors()
            .skip(1)
            .take(32)
            .map(|dir| dir.join("vendor"))
            .find(|p| modules::directory(root, p))
        else {
            return Ok(map);
        };
        let mut budget = 8 * 1024 * 1024;
        let installed = vendor.join("composer/installed.json");
        if let Some(data) = metadata(root, &installed, budget)
            && let Some(packages) = data.get("packages").unwrap_or(&data).as_array()
        {
            for package in packages {
                check_cancel(search.q.cancel)?;
                if let Some(name) = package["name"].as_str().map(Path::new)
                    && source::safe(name)
                    && name.components().count() == 2
                {
                    map.add(&vendor.join(name), package);
                }
            }
        } else {
            // Partial installations may contain only individual manifests.
            // Inspect package roots, never walk the source trees.
            let packages = dirs(root, &vendor).flat_map(|publisher| dirs(root, &publisher));
            for (i, package) in packages.enumerate() {
                check_cancel(search.q.cancel)?;
                if i >= 512 || budget == 0 {
                    search.truncated = true;
                    break;
                }
                if let Ok(s) =
                    crate::read_text(root, &package.join("composer.json"), budget.min(512 * 1024))
                {
                    budget -= s.len();
                    if let Ok(data) = serde_json::from_str(&s) {
                        map.add(&package, &data);
                    }
                }
            }
        }
        map.mappings
            .sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        Ok(map)
    }

    fn add(&mut self, package: &Path, data: &Value) {
        let Some(entries) = data["autoload"]["psr-4"].as_object() else {
            return;
        };
        for (namespace, value) in entries {
            if !namespace.is_empty() && !namespace.ends_with('\\') {
                continue;
            }
            let paths = value
                .as_array()
                .map_or(std::slice::from_ref(value), Vec::as_slice);
            for path in paths.iter().filter_map(Value::as_str) {
                let dir = Path::new(path);
                if !dir.is_absolute() && source::safe(&package.join(dir)) {
                    self.mappings
                        .push((namespace.to_ascii_lowercase(), package.join(dir)));
                }
            }
        }
    }

    pub(super) fn sources(&self, search: &mut Search<'_>, owner: &str) -> Result<Vec<SourceId>> {
        let id = search.q.source;
        let mut hits = Vec::new();
        let mut remaining = 8192;
        for (prefix, dir) in &self.mappings {
            check_cancel(search.q.cancel)?;
            let Some(class) = owner.strip_prefix(prefix) else {
                continue;
            };
            if remaining == 0 || hits.len() >= 32 {
                search.truncated = true;
                break;
            }
            if let Some(path) = class_file(id.project_root(), dir, class, &mut remaining)
                && let Some(source) = composer_target(id, &path)
                && !hits.contains(&source)
            {
                hits.push(source);
            }
        }
        search.truncated |= remaining == 0;
        Ok(hits)
    }
}

fn metadata(root: &Path, path: &Path, limit: usize) -> Option<Value> {
    serde_json::from_str(&crate::read_text(root, path, limit).ok()?).ok()
}

fn dirs(root: &Path, dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let base = dir.to_owned();
    fs::read_dir(root.join(dir))
        .into_iter()
        .flatten()
        .take(1024)
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(move |e| base.join(e.file_name()))
        .filter(|p| source::safe(p))
}

// Type keys are case folded. Recover the real spelling for case-sensitive
// filesystems and for the source identity stored in tabs and history.
fn class_file(
    root: &Path,
    directory: &Path,
    class: &str,
    remaining: &mut usize,
) -> Option<PathBuf> {
    if !modules::directory(root, directory) || class.is_empty() {
        return None;
    }
    let mut path = directory.to_owned();
    let name = format!("{class}.php");
    let mut parts = name.split('\\').peekable();
    while let Some(part) = parts.next() {
        let mut matched = None;
        for entry in fs::read_dir(root.join(&path)).ok()?.flatten() {
            *remaining = remaining.checked_sub(1)?;
            if entry.file_name().eq_ignore_ascii_case(part) {
                let kind = entry.file_type().ok()?;
                let expected = if parts.peek().is_some() {
                    kind.is_dir()
                } else {
                    kind.is_file()
                };
                if matched.is_some() || !expected {
                    return None;
                }
                matched = Some(entry.file_name());
            }
        }
        path.push(matched?);
    }
    Some(path)
}
