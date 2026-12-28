//! Read-only identities for Node packages resolved inside the current checkout.
use super::*;
use serde_json::Value;

pub(super) fn package_name(spec: &str) -> Option<&str> {
    if project_spec(spec) || !source::safe(Path::new(spec)) {
        return None;
    }
    let mut parts = spec.split('/');
    let first = parts.next()?;
    let name = if first.starts_with('@') {
        let second = parts.next()?;
        if first.len() == 1 || second.is_empty() {
            return None;
        }
        &spec[..first.len() + 1 + second.len()]
    } else {
        first
    };
    (name.len() <= 214
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@/._-".contains(&b)))
    .then_some(name)
}

// Only diagnose an unambiguous package on the actual binding path. A
// missing member or subpath of an installed package is a different problem.
pub(in crate::navigation) fn missing<'a>(search: &'a Search<'_>) -> Option<&'a str> {
    if search.npm_packages.len() != 1 {
        return None;
    }
    let name = search.npm_packages.first()?;
    let source = search.q.source;
    let root = source.project_root();
    let mut declared = false;
    for dir in source.git_path()?.ancestors().skip(1).take(32) {
        let base = root.join(dir);
        if base.join(".pnp.cjs").try_exists().ok()? || base.join(".pnp.js").try_exists().ok()? {
            return None;
        }
        let package = base.join("node_modules").join(name);
        if !matches!(package.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            return None;
        }
        let manifest = dir.join("package.json");
        if !declared && root.join(&manifest).try_exists().ok()? {
            let text = crate::read_text(root, &manifest, 512 * 1024).ok()?;
            let meta: Value = serde_json::from_str(&text).ok()?;
            declared = [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ]
            .iter()
            .any(|&section| meta[section][name].is_string());
            if !declared {
                return None;
            }
        }
        if dir.as_os_str().is_empty() {
            return declared.then_some(name.as_str());
        }
    }
    None
}

// TypeScript can return a wildcard declaration for an SFC. A literal subpath
// to the installed component is stronger evidence than a generic *.vue shim.
pub(in crate::navigation) fn component(
    search: &mut Search<'_>,
    spec: &str,
) -> Result<Option<Target>> {
    let path = Path::new(spec);
    if !source::safe(path)
        || project_spec(spec)
        || LanguageId::detect(path) != LanguageId::Vue
        || path.iter().any(|part| part == "node_modules")
    {
        return Ok(None);
    }
    let source = search.q.source;
    let file = source.root().join(source.path());
    let Ok(relative) = file.strip_prefix(source.project_root()) else {
        return Ok(None);
    };
    for parent in relative.ancestors().skip(1).take(32) {
        check_cancel(search.q.cancel)?;
        let candidate = parent.join("node_modules").join(path);
        if let Some(dep) = target(source, &candidate) {
            let limit = search.lsp_bytes;
            return Ok(search.load_bounded(&dep, Some(limit))?.and_then(|doc| {
                let at = doc.text.len() - doc.text.trim_start().len();
                doc.at_offset(dep, at, Evidence::Package)
            }));
        }
    }
    Ok(None)
}

pub(in crate::navigation) fn is_dependency(id: &SourceId) -> bool {
    matches!(id.origin(), Origin::Dependency { root, .. }
        if root.strip_prefix(id.project_root()).is_ok_and(|p| p.iter().any(|c| c == "node_modules"))
        && ecma::module_path(id.path()))
}

/// Use the innermost package for nested installations and resolved pnpm
/// locations. Validate the actual package directory before using it as a root.
pub(in crate::navigation) fn target(id: &SourceId, relative: &Path) -> Option<SourceId> {
    if !ecma::module_path(relative) || !source::safe(relative) {
        return None;
    }
    let modules = relative.ancestors().find(|p| p.ends_with("node_modules"))?;
    let mut parts = relative.strip_prefix(modules).ok()?.iter();
    let first = parts.next()?.to_str()?;
    let mut name = PathBuf::from(first);
    if first.starts_with('@') {
        name.push(parts.next()?);
    }
    let package = modules.join(&name);
    let root = id.project_root();
    if !modules::directory(root, &package) {
        return None;
    }
    let manifest = crate::read_text(root, &package.join("package.json"), 512 * 1024).ok()?;
    let meta: Value = serde_json::from_str(&manifest).ok()?;
    let module = meta["name"].as_str()?;
    if module != name.to_str()? || module.chars().any(char::is_control) {
        return None;
    }
    let version = meta["version"]
        .as_str()
        .filter(|v| {
            !v.is_empty() && v.len() <= 128 && !v.chars().any(|c| c.is_control() || c == '/')
        })
        .unwrap_or("npm");
    id.at(
        Origin::Dependency {
            root: root.join(package),
            module: module.to_owned(),
            version: version.to_owned(),
        },
        parts.as_path(),
    )
    .ok()
}
