//! Read local metadata on the discovery worker. Never start an SDK to get its version.
use super::*;
use alula_platform::i18n::tr;
use std::collections::BTreeMap;

pub(in crate::ui) struct SdkLocation {
    pub(in crate::ui) path: PathBuf,
    pub(super) source: &'static str,
    pub(in crate::ui) version: Option<String>,
}

// The three JS-family rows must use the very same input, draft and override.
pub(super) fn fields(language: &str) -> std::ops::Range<usize> {
    let key = match language {
        "go" => return 0..GO.len(),
        "typescript" | "javascript" | "vue" => "node",
        other => other,
    };
    let Some(index) = KINDS.iter().position(|kind| kind.key() == key) else {
        return 0..0;
    };
    let field = OTHER + index;
    field..field + 1
}

pub(super) fn label(field: usize) -> &'static str {
    if field < GO.len() {
        return GO[field];
    }
    match KINDS[field - OTHER] {
        Kind::Python => "Python",
        Kind::Java => "JDK",
        Kind::Php => "PHP CLI",
        Kind::C => "C SDK",
        Kind::Rust => tr("Rust 工具链"),
        Kind::Node => tr("Node.js（共享）"),
    }
}

pub(super) fn detect(
    go: &GoPaths,
    roots: &BTreeMap<String, PathBuf>,
    project: Option<&Path>,
) -> BTreeMap<usize, SdkLocation> {
    let mut found = BTreeMap::new();
    for (i, path) in go.paths.iter().enumerate() {
        if let Some(path) = path {
            found.insert(
                i,
                SdkLocation {
                    path: path.clone(),
                    source: go.sources[i],
                    version: if i == 0 { version("go", path) } else { None },
                },
            );
        }
    }
    for (i, kind) in KINDS.iter().enumerate() {
        if let Some(sdk) = kind.for_project(roots, project) {
            found.insert(
                OTHER + i,
                SdkLocation {
                    version: versions::installed(&sdk),
                    path: sdk.root,
                    source: sdk.source,
                },
            );
        }
    }
    found
}

mod versions;
use versions::version;

#[cfg(test)]
mod tests;
