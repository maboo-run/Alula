//! Offline Go package roots. A manifest is data, never a command or a grant
//! to read arbitrary paths outside the project.
use super::{
    Origin, SourceId,
    source::safe,
    toolchain::{HOST, env_dir, path_dirs},
};
use crate::read_text;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Modules {
    module: String,
    dir: PathBuf,
    requirements: HashMap<String, String>,
    replacements: HashMap<String, Replacement>,
}

#[derive(Debug)]
pub struct MissingGoModule {
    pub module: String,
    pub version: String,
}

impl std::fmt::Display for MissingGoModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&tf!(
            "请先下载 Go 依赖 {}@{}",
            "Download Go dependency {}@{} first",
            self.module,
            self.version
        ))
    }
}
impl std::error::Error for MissingGoModule {}

enum Replacement {
    Directory(String),
    Cached(String, String),
}

// Finder does not inherit the shell's Go variables. Read only the per-user
// Go configuration, without running the toolchain or evaluating a project file.
fn go_setting(key: &str) -> Option<PathBuf> {
    if let Some(path) = env::var_os(key).filter(|v| !v.is_empty()) {
        return Some(path.into());
    }
    let path = if let Some(p) = env::var_os("GOENV").filter(|v| !v.is_empty()) {
        PathBuf::from(p)
    } else if cfg!(target_os = "macos") {
        env::home_dir()?.join("Library/Application Support/go/env")
    } else if cfg!(windows) {
        env_dir("APPDATA")?.join("go/env")
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .or_else(|| env::var_os("APPDATA"))
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|h| h.join(".config")))?
            .join("go/env")
    };
    if !path.is_absolute() || !path.is_file() || path.metadata().ok()?.len() > 128 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().rev().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k == key && !v.is_empty()).then(|| PathBuf::from(v))
    })
}
#[derive(Default, Clone, Debug)]
pub struct GoPaths {
    // GOROOT, GOPATH, GOMODCACHE in that order. These are never process-global.
    pub paths: [Option<PathBuf>; 3],
    pub sources: [&'static str; 3],
}
impl GoPaths {
    pub fn detect(source: Option<&SourceId>, custom: [Option<PathBuf>; 3]) -> Self {
        let mut paths = custom;
        let mut sources = [tr("手动指定"); 3];
        for (i, key) in ["GOROOT", "GOPATH", "GOMODCACHE"].into_iter().enumerate() {
            if paths[i].is_some() {
                continue;
            }
            sources[i] = if env::var_os(key).is_some() {
                tr("环境变量")
            } else {
                tr("Go 用户配置")
            };
            paths[i] = go_setting(key)
                .and_then(|p| {
                    if i == 1 {
                        env::split_paths(&p).next()
                    } else {
                        Some(p)
                    }
                })
                .filter(|p| p.is_absolute() && p.is_dir() && (i != 0 || p.join("src").is_dir()));
        }
        if paths[0].is_none() {
            let sdk = source.map(preferred_sdk).unwrap_or_default();
            paths[0] = installed_sdk(&sdk);
            sources[0] = tr("本机 SDK");
        }
        if paths[1].is_none() {
            paths[1] = env::home_dir().map(|h| h.join("go"));
            sources[1] = tr("默认工作区");
        }
        if paths[2].is_none() {
            paths[2] = paths[1].as_ref().map(|p| p.join("pkg/mod"));
            sources[2] = "GOPATH/pkg/mod";
        }
        for (i, path) in paths.iter_mut().enumerate() {
            *path = path
                .take()
                .filter(|p| p.is_absolute() && p.is_dir() && (i != 0 || p.join("src").is_dir()))
                .and_then(|p| p.canonicalize().ok());
        }
        Self { paths, sources }
    }
}
// Keep the workspace toolchain across hops into dependencies. Never use
// a dependency's own go.mod to choose which executable to start.
fn preferred_sdk(source: &SourceId) -> String {
    go_workspace(source).1
}

/// The protocol workspace follows the same manifests as SDK discovery.
/// Never widen the trusted source root when following a dependency.
pub(super) fn go_workspace(source: &SourceId) -> (PathBuf, String) {
    let path = source.git_path().unwrap_or(Path::new("go.mod"));
    let workspace = go_setting("GOWORK");
    let mut module = None;
    for dir in path.ancestors().skip(1).take(32) {
        let read = |name| read_text(source.project_root(), &dir.join(name), 512 * 1024).ok();
        if workspace.as_deref().is_none_or(|p| {
            p == Path::new("auto") || p == source.project_root().join(dir).join("go.work")
        }) && let Some(text) = read("go.work")
            && let Some(version) = sdk_version(&text)
        {
            return (source.project_root().join(dir), version);
        }
        if module.is_none() {
            module = read("go.mod").map(|text| (dir, text));
        }
    }
    module.map_or_else(
        || (source.project_root().to_owned(), String::new()),
        |(dir, text)| {
            (
                source.project_root().join(dir),
                sdk_version(&text).unwrap_or_default(),
            )
        },
    )
}

fn sdk_version(text: &str) -> Option<String> {
    let mut version = None;
    for line in text.lines() {
        let mut words = line.split("//").next()?.split_whitespace();
        match (words.next(), words.next()) {
            (Some("go"), Some(v)) => version = Some(v.to_owned()),
            (Some("toolchain"), Some(tool)) if tool.starts_with("go") => {
                return Some(tool[2..].to_owned());
            }
            _ => {}
        }
    }
    version
}

fn installed_sdk(preferred: &str) -> Option<PathBuf> {
    let requested = preferred
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_default();
    let mut installed = Vec::new();
    if let Some(home) = env::home_dir()
        && let Ok(entries) = std::fs::read_dir(home.join("sdk"))
    {
        for entry in entries.flatten().take(256) {
            let name = entry.file_name();
            let Some(v) = name.to_str().and_then(|n| n.strip_prefix("go")) else {
                continue;
            };
            let Ok(version) = v
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
            else {
                continue;
            };
            let src = entry.path().join("src");
            if version.len() >= 2 && src.is_dir() {
                // Prefer the requested patch, then a newer patch on the same
                // Go release line before consulting the general PATH.
                let compatible =
                    requested.len() >= 2 && version[..2] == requested[..2] && version >= requested;
                installed.push((
                    compatible && v == preferred,
                    compatible,
                    version,
                    entry.path(),
                ));
            }
        }
    }
    installed.sort();
    if let Some((_, true, _, src)) = installed.last() {
        return src.canonicalize().ok();
    }
    for bin in path_dirs() {
        if let Some(path) = HOST.candidate(&bin.join("go"), false)
            && let Ok(go) = path.canonicalize()
            && let Some(root) = go.parent().and_then(Path::parent)
            && root.join("src/runtime").is_dir()
        {
            return Some(root.to_owned());
        }
    }
    let common = if cfg!(windows) {
        env_dir("ProgramFiles")
            .map(|p| p.join("Go"))
            .into_iter()
            .chain(env_dir("SystemRoot").and_then(|p| p.parent().map(|dir| dir.join("Go"))))
            .collect::<Vec<_>>()
    } else {
        [
            "/opt/homebrew/opt/go/libexec",
            "/usr/local/go",
            "/usr/lib/go",
            "/usr/local/opt/go/libexec",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    };
    common
        .into_iter()
        .find(|p| p.join("src").is_dir())
        .or_else(|| installed.pop().map(|(_, _, _, src)| src))?
        .canonicalize()
        .ok()
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub(super) struct Package(pub Origin, pub PathBuf);
impl Package {
    pub fn root<'a>(&'a self, id: &'a SourceId) -> &'a Path {
        match &self.0 {
            Origin::Project => id.project_root(),
            Origin::Virtual(v) => v.directory.path(),
            Origin::Dependency { root, .. } => root,
        }
    }
    pub fn of(id: &SourceId) -> Self {
        Self(
            id.origin().clone(),
            id.path().parent().unwrap_or(Path::new("")).to_owned(),
        )
    }
}
fn module_suffix<'a>(import: &'a str, module: &str) -> Option<&'a str> {
    if module.is_empty() {
        return None;
    }
    if import == module {
        Some("")
    } else {
        import.strip_prefix(module)?.strip_prefix('/')
    }
}
fn escape(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_uppercase() {
            out.push('!');
            out.push(ch.to_ascii_lowercase())
        } else {
            out.push(ch)
        }
    }
    out
}
pub(super) fn directory(root: &Path, relative: &Path) -> bool {
    if !relative.as_os_str().is_empty() && !safe(relative) {
        return false;
    }
    let mut current = root.to_owned();
    for c in relative.components() {
        current.push(c);
        if !current.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    true
}
impl Modules {
    pub fn read(id: &SourceId) -> Self {
        let mut m = Self::default();
        for dir in id.path().ancestors().skip(1).take(32) {
            let Ok(text) = read_text(id.root(), &dir.join("go.mod"), 512 * 1024) else {
                continue;
            };
            m.dir = dir.to_owned();
            let mut group = "";
            let mut specific = Vec::new();
            for raw in text.lines() {
                let mut words = raw.split("//").next().unwrap_or("").split_whitespace();
                let key = if group.is_empty() {
                    words.next().unwrap_or("")
                } else {
                    group
                };
                let args = words.map(|s| s.trim_matches('"')).collect::<Vec<_>>();
                match (key, args.as_slice()) {
                    (_, ["("]) => group = key,
                    (_, [")"]) => group = "",
                    ("module", [module]) => m.module = module.to_string(),
                    ("require", [module, version]) => {
                        m.requirements
                            .insert(module.to_string(), version.to_string());
                    }
                    ("replace", args) => {
                        let Some((left, right)) = args
                            .iter()
                            .position(|a| *a == "=>")
                            .map(|n| (&args[..n], &args[n + 1..]))
                        else {
                            continue;
                        };
                        let to = match right {
                            [path] => Replacement::Directory(path.to_string()),
                            [module, version] => {
                                Replacement::Cached(module.to_string(), version.to_string())
                            }
                            _ => continue,
                        };
                        match left {
                            [name] => {
                                m.replacements.insert(name.to_string(), to);
                            }
                            [name, v] => specific.push((name.to_string(), v.to_string(), to)),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            for (name, v, to) in specific {
                if m.requirements.get(&name) == Some(&v) {
                    m.replacements.insert(name, to);
                }
            }
            break;
        }
        m
    }
    pub fn name(&self, id: &SourceId) -> String {
        let dir = id.path().parent().unwrap_or(Path::new(""));
        let relative = dir
            .strip_prefix(&self.dir)
            .unwrap_or(dir)
            .to_string_lossy()
            .replace('\\', "/");
        let module = match id.origin() {
            Origin::Dependency { module, .. } if module == "std" => {
                return relative;
            }
            Origin::Dependency { module, .. } if self.dir.as_os_str().is_empty() => module,
            _ => &self.module,
        };
        format!("{module}/{relative}")
            .trim_end_matches('/')
            .to_string()
    }
    // A gopls URI alone does not authorize arbitrary paths. Reuse the same
    // roots and module/version selection as offline navigation.
    pub(super) fn server_dependency(
        &self,
        id: &SourceId,
        file: &Path,
        paths: &GoPaths,
    ) -> Option<SourceId> {
        if file.extension()? != "go" {
            return None;
        }
        if let Some(sdk) = &paths.paths[0] {
            let root = sdk.join("src");
            if let Ok(relative) = file.strip_prefix(&root) {
                if !directory(sdk, Path::new("src")) {
                    return None;
                }
                return id
                    .at(
                        Origin::Dependency {
                            root,
                            module: "std".into(),
                            version: "GOROOT".into(),
                        },
                        relative,
                    )
                    .ok();
            }
        }
        if id.git_path().is_none()
            && let Ok(relative) = file.strip_prefix(id.root())
        {
            return id.at(id.origin().clone(), relative).ok();
        }
        let resolve = |import: &str| {
            let pkg = self.locate(id, import, paths)?;
            if !matches!(pkg.0, Origin::Dependency { .. }) {
                return None;
            }
            let path = file.strip_prefix(pkg.root(id)).ok()?;
            id.at(pkg.0, path).ok()
        };
        if let Ok(relative) = file.strip_prefix(id.root()) {
            if let Ok(vendored) = relative.strip_prefix(self.dir.join("vendor")) {
                let import = vendored.parent()?.to_str()?;
                #[cfg(windows)]
                let import = &import.replace('\\', "/");
                return resolve(import);
            }
            if self.local_dependency(relative) {
                return self
                    .replacements
                    .iter()
                    .filter(|(_, to)| matches!(to, Replacement::Directory(_)))
                    .find_map(|(module, _)| resolve(module));
            }
        }
        // Compare the escaped module prefix first. Only inspect a directory
        // when the returned file could belong to that go.mod requirement.
        let cache_path = file.strip_prefix(paths.paths[2].as_ref()?).ok()?.to_str()?;
        let (name, _) = cache_path.split_once('@')?;
        #[cfg(windows)]
        let name = name.replace('\\', "/");
        self.requirements
            .keys()
            .chain(self.replacements.keys())
            .find_map(|module| {
                let installed = match self.replacements.get(module) {
                    Some(Replacement::Directory(_)) => return None,
                    Some(Replacement::Cached(to, _)) => to,
                    None => module,
                };
                if name == escape(installed) {
                    resolve(module)
                } else {
                    None
                }
            })
    }
    pub(super) fn local_dependency(&self, path: &Path) -> bool {
        self.replacements.values().any(|to| {
            let Replacement::Directory(relative) = to else {
                return false;
            };
            super::imports::relative(&self.dir, Path::new(relative))
                .is_some_and(|dir| !dir.as_os_str().is_empty() && path.starts_with(dir))
        })
    }
    fn required_module(&self, import: &str) -> Option<&str> {
        self.requirements
            .keys()
            .chain(self.replacements.keys())
            .filter(|m| module_suffix(import, m).is_some())
            .max_by_key(|m| m.len())
            .map(String::as_str)
    }

    fn cached_module<'a>(&'a self, module: &'a str) -> Option<(&'a str, &'a str)> {
        let (name, version) = match self.replacements.get(module) {
            Some(Replacement::Directory(_)) => return None,
            Some(Replacement::Cached(name, version)) => (name.as_str(), version.as_str()),
            None => (module, self.requirements.get(module)?.as_str()),
        };
        (safe(Path::new(name))
            && !name.contains(['\\', ':'])
            && version.starts_with('v')
            && !version.contains(['/', '\\', ':']))
        .then_some((name, version))
    }

    pub(super) fn resolve_import(
        &self,
        id: &SourceId,
        import: &str,
        paths: &GoPaths,
    ) -> anyhow::Result<Package> {
        if let Some(pkg) = self.locate(id, import, paths) {
            return Ok(pkg);
        }
        if let Some((name, version)) = self
            .required_module(import)
            .and_then(|m| self.cached_module(m))
        {
            return Err(MissingGoModule {
                module: name.to_owned(),
                version: version.to_owned(),
            }
            .into());
        }
        anyhow::bail!(tf!(
            "未找到已安装依赖 {import} 的源码",
            "Source missing for installed dependency {import}"
        ))
    }

    pub fn locate(&self, id: &SourceId, import: &str, paths: &GoPaths) -> Option<Package> {
        if !safe(Path::new(import)) || import.contains(['\\', ':']) {
            return None;
        }
        if let Some(sub) = module_suffix(import, &self.module) {
            return Some(Package(id.origin().clone(), self.dir.join(sub)));
        }
        if matches!(id.origin(), Origin::Project)
            && let Some(path) = workspace_package(id, import)
        {
            return Some(Package(Origin::Project, path));
        }
        let vendor = self.dir.join("vendor");
        if directory(id.root(), &vendor.join(import)) {
            return Some(Package(
                Origin::Dependency {
                    root: id.root().join(vendor).join(import),
                    module: import.into(),
                    version: "vendor".into(),
                },
                PathBuf::new(),
            ));
        }
        if let Some(module) = self.required_module(import) {
            let sub = module_suffix(import, module)?;
            let (root, version) =
                if let Some(Replacement::Directory(path)) = self.replacements.get(module) {
                    if !path.starts_with("./") && !path.starts_with("../") {
                        return None;
                    }
                    let dir = super::imports::relative(&self.dir, Path::new(path))?;
                    if !directory(id.root(), &dir) {
                        return None;
                    }
                    (id.root().join(dir), "local".into())
                } else {
                    let (cache_name, version) = self.cached_module(module)?;
                    let cache = paths.paths[2].as_ref()?;
                    let rel = PathBuf::from(format!("{}@{}", escape(cache_name), escape(version)));
                    if !directory(cache, &rel) {
                        return None;
                    }
                    (cache.join(rel), version.to_owned())
                };
            return Some(Package(
                Origin::Dependency {
                    root,
                    module: module.to_owned(),
                    version,
                },
                sub.into(),
            ));
        }
        if !import.split('/').next()?.contains('.')
            && let Some(sdk) = &paths.paths[0]
        {
            let root = sdk.join("src");
            if directory(sdk, &Path::new("src").join(import)) {
                return Some(Package(
                    Origin::Dependency {
                        root,
                        module: "std".into(),
                        version: "GOROOT".into(),
                    },
                    import.into(),
                ));
            }
        }
        // Legacy GOPATH mode only. An unversioned checkout must not override
        // the dependency versions selected by a module.
        if self.module.is_empty()
            && let Some(workspace) = &paths.paths[1]
        {
            let dir = Path::new("src").join(import);
            if directory(workspace, &dir) {
                return Some(Package(
                    Origin::Dependency {
                        root: workspace.join(dir),
                        module: import.into(),
                        version: "GOPATH".into(),
                    },
                    PathBuf::new(),
                ));
            }
        }
        None
    }
}

// Resolve only workspaces inside the opened root. Never follow an arbitrary
// sibling checkout just because an untrusted manifest points at it.
fn workspace_package(id: &SourceId, import: &str) -> Option<PathBuf> {
    for dir in id.path().ancestors().skip(1).take(32) {
        let Ok(work) = read_text(id.root(), &dir.join("go.work"), 128 * 1024) else {
            continue;
        };
        let mut group = false;
        let mut best = None;
        let mut longest = 0;
        let mut remaining = 64;
        for line in work.lines() {
            let line = line.split("//").next()?.trim();
            if line.is_empty() {
                continue;
            }
            if line == ")" {
                group = false;
                continue;
            }
            let path = if group {
                line
            } else if let Some(path) = line.strip_prefix("use ") {
                path.trim()
            } else {
                continue;
            };
            if path == "(" {
                group = true;
                continue;
            }
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            let path = path.trim_matches('"');
            let Some(relative) = super::imports::relative(dir, Path::new(path)) else {
                continue;
            };
            let Ok(manifest) = read_text(id.root(), &relative.join("go.mod"), 256 * 1024) else {
                continue;
            };
            let Some(module) = manifest
                .lines()
                .find_map(|l| l.trim().strip_prefix("module ")?.split_whitespace().next())
            else {
                continue;
            };
            if module.len() > longest
                && let Some(suffix) = module_suffix(import, module)
            {
                best = Some(relative.join(suffix));
                longest = module.len();
            }
        }
        return best;
    }
    None
}

#[test]
fn go_server_targets_stay_within_selected_dependency_versions() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let project = base.join("repo");
    let cache = base.join("mods");
    for dir in [
        "repo/local",
        "repo/vendor/org.test/widget",
        "mods/org.test/!box@v1.0.0",
        "mods/org.test/!box@v2.0.0",
        "mods/org.test/other@v1.0.0",
        "sdk/src/fmt",
    ] {
        std::fs::create_dir_all(base.join(dir)).unwrap();
    }
    std::fs::write(
        project.join("go.mod"),
        "module shop\nrequire org.test/Box v1.0.0\nreplace org.test/local => ./local\n",
    )
    .unwrap();
    let id = SourceId::project(&project, Path::new("main.go")).unwrap();
    let paths = GoPaths {
        paths: [Some(base.join("sdk")), None, Some(cache)],
        ..Default::default()
    };
    let modules = Modules::read(&id);
    for path in [
        "repo/local/x.go",
        "repo/vendor/org.test/widget/lib.go",
        "mods/org.test/!box@v1.0.0/x.go",
        "sdk/src/fmt/print.go",
    ] {
        let file = base.join(path);
        let source = modules.server_dependency(&id, &file, &paths).unwrap();
        assert_eq!(source.root().join(source.path()), file);
        assert!(source.git_path().is_none());
    }
    for path in [
        "mods/org.test/!box@v2.0.0/x.go",
        "mods/org.test/other@v1.0.0/x.go",
        "sdk/src/.git/object.go",
        "sdk/src/fmt/keys.txt",
        "outside/main.go",
    ] {
        assert!(
            modules
                .server_dependency(&id, &base.join(path), &paths)
                .is_none(),
            "{path}"
        );
    }
}
