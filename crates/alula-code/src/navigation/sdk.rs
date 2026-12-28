//! Locate installed toolchains without executing a shell, a compiler or project code.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::{collections::BTreeMap, env, process::Command};
use toolchain::{HOST, env_dir, path_dirs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Python,
    Java,
    Php,
    C,
    Rust,
    Node,
}
use Kind::*;
pub const KINDS: [Kind; 6] = [Python, Java, Php, C, Rust, Node];
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installation {
    pub kind: Kind,
    pub root: PathBuf,
    pub source: &'static str,
    // A shared prefix can have several interpreters. Keep the selected
    // executable distinct from the directory used to find library sources.
    selected_tool: Option<PathBuf>,
}

fn children(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut v = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|p| p.file_name().to_string_lossy().starts_with(prefix))
        .map(|p| p.path())
        .filter(|p| p.is_dir())
        .take(64)
        .collect::<Vec<_>>();
    v.sort_by_key(|p| {
        std::cmp::Reverse(
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|v| v.parse::<u32>().ok())
                .collect::<Vec<_>>(),
        )
    });
    v
}

/// Resolve installed programs without running them. Virtual environments
/// need their own bin path even when the interpreter links to a global SDK.
fn installed_binary(path: &Path, preserve_link: bool) -> Result<(PathBuf, PathBuf)> {
    ensure!(HOST.executable(path), tr("请选择具有执行权限的程序文件"));
    let tool = if preserve_link {
        path.parent()
            .context(tr("无法确定程序目录"))?
            .canonicalize()?
            .join(path.file_name().context(tr("缺少程序名"))?)
    } else {
        path.canonicalize()?
    };
    let root = HOST
        .sdk_root(&tool)
        .filter(|p| p.parent().is_some())
        .context(tr("无法确定安装根目录"))?;
    Ok((root.to_owned(), tool))
}

/// Locate metadata next to the selected tool, following package manager
/// links without executing the program or requiring execute permission.
pub fn metadata_root(root: &Path, name: &str) -> Option<PathBuf> {
    let tool = HOST
        .tool_file(root, name, Path::is_file)?
        .canonicalize()
        .ok()?;
    HOST.sdk_root(&tool).map(Path::to_owned)
}

pub fn go_root(path: &Path) -> Result<PathBuf> {
    let root = if path.is_file() {
        ensure!(HOST.name(path) == "go", tr("请选择 Go SDK 目录或 bin/go"));
        installed_binary(path, false)?.0
    } else {
        ensure!(
            path.is_absolute() && path.is_dir(),
            tr("请选择 Go SDK 目录或 bin/go")
        );
        if HOST.is_bin(path, false) {
            path.parent().unwrap_or(path).canonicalize()?
        } else {
            path.canonicalize()?
        }
    };
    ensure!(
        root.join("src/runtime").is_dir(),
        tr("SDK 根目录中未找到 src/runtime")
    );
    Ok(root)
}

pub fn python_minor(name: &str) -> Option<u8> {
    let suffix = name.strip_prefix("python3.")?;
    if !suffix.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    suffix.parse().ok()
}

impl Kind {
    pub fn for_language(lang: LanguageId) -> Option<Self> {
        Some(match lang {
            LanguageId::Python => Python,
            LanguageId::Java => Java,
            LanguageId::Php => Php,
            LanguageId::C => C,
            LanguageId::Rust => Rust,
            LanguageId::JavaScript | LanguageId::TypeScript | LanguageId::Tsx | LanguageId::Vue => {
                Node
            }
            _ => return None,
        })
    }
    pub fn key(self) -> &'static str {
        match self {
            Python => "python",
            Java => "java",
            Php => "php",
            C => "c",
            Rust => "rust",
            Node => "node",
        }
    }
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Python => (
                tr("Python · 解释器与虚拟环境"),
                tr("Python 安装目录或虚拟环境，支持标准库与 site-packages"),
            ),
            Java => (
                "Java · JDK",
                tr("选择 JDK 根目录或 macOS 的 .jdk 包，用于 JAVA_HOME"),
            ),
            Php => ("PHP · PHP CLI", tr("选择 PHP 安装目录或 PHP CLI 程序")),
            C => (
                tr("C · SDK / 编译器"),
                tr("选择系统 SDK、头文件目录或 Clang / GCC 安装目录"),
            ),
            Rust => (
                tr("Rust · 工具链"),
                tr("选择含 bin/rustc 的工具链目录，可使用已安装的 rust-src"),
            ),
            Node => (
                "JavaScript / TypeScript · Node.js",
                tr("选择 Node.js 安装目录或程序，供 JS、TS、Intelephense 和 Pyright 使用"),
            ),
        }
    }
    fn tools(self) -> &'static [&'static str] {
        match self {
            Python => &["python3", "python"],
            Java => &["javac"],
            Php => &["php"],
            C => &["clang", "gcc", "cc"],
            Rust => &["rustc"],
            Node => &["node"],
        }
    }
    fn envs(self) -> &'static [&'static str] {
        match self {
            Python => &["VIRTUAL_ENV", "CONDA_PREFIX", "PYTHONHOME"],
            Java => &["JAVA_HOME", "JDK_HOME"],
            Php => &["PHP_HOME"],
            C => &["SDKROOT"],
            Rust => &["RUST_SYSROOT"],
            Node => &["NODE_HOME", "NVM_BIN"],
        }
    }
    /// Validate a manual selection. Directories retain the legacy root format.
    /// Keep the original executable path so a versioned link survives a reinstall.
    pub fn validate_selection(self, path: &Path) -> Result<PathBuf> {
        if path.is_file() {
            self.resolve_tool(path)?;
            Ok(path.to_owned())
        } else {
            self.validate(path)
        }
    }

    fn resolve_tool(self, path: &Path) -> Result<Installation> {
        let name = HOST.name(path);
        let name = name.as_ref();
        let matches = self.tools().contains(&name)
            || (self == Java && name == "java")
            || (self == Python && python_minor(name).is_some());
        ensure!(
            matches,
            tf!(
                "请选择对应的 SDK 目录或 {} 可执行文件",
                "Choose the SDK folder or {} executable",
                self.tools()[0]
            )
        );
        let venv = self == Python
            && path
                .parent()
                .and_then(Path::parent)
                .is_some_and(|p| p.join("pyvenv.cfg").is_file());
        let proxy = self == Rust && HOST.name(&path.canonicalize()?) == "rustup";
        let (root, tool) = installed_binary(path, venv || proxy)?;
        if self == Java {
            ensure!(
                HOST.tool(&root, "javac").is_some(),
                tr("请选择包含 javac 的 JDK")
            );
        }
        Ok(Installation {
            kind: self,
            root,
            source: tr("手动指定"),
            selected_tool: Some(tool),
        })
    }

    pub fn validate(self, path: &Path) -> Result<PathBuf> {
        ensure!(
            path.is_absolute() && path.is_dir(),
            tr("请选择存在的绝对目录")
        );
        let mut root = path.to_path_buf();
        if HOST.is_bin(&root, self == Python) {
            root.pop();
        }
        if self == Java && root.join("Contents/Home").is_dir() {
            root.push("Contents/Home");
        }
        let root = root.canonicalize()?;
        let tool = self.tools().iter().any(|t| HOST.tool(&root, t).is_some());
        let sources = match self {
            Python => {
                !children(&root.join("lib"), "python3").is_empty() || root.join("Lib").is_dir()
            }
            C => {
                root.join("usr/include").is_dir()
                    || root.join("include").is_dir()
                    || root.ends_with("include")
            }
            _ => false,
        };
        ensure!(
            root.parent().is_some() && (tool || sources),
            tf!(
                "未找到对应的工具链，请检查目录或 {} 程序",
                "Toolchain missing. Check the folder or {} executable",
                self.tools()[0]
            )
        );
        Ok(root)
    }
    pub fn for_project(
        self,
        roots: &BTreeMap<String, PathBuf>,
        project: Option<&Path>,
    ) -> Option<Installation> {
        if self == Python
            && !roots.contains_key(self.key())
            && let Some(project) = project
        {
            for name in [".venv", "venv"] {
                let dir = project.join(name);
                if !dir.is_symlink()
                    && dir.join("pyvenv.cfg").is_file()
                    && let Ok(root) = self.validate(&dir)
                    && root.starts_with(project)
                {
                    return Some(Installation {
                        kind: self,
                        root,
                        source: tr("项目虚拟环境（仅读取源码）"),
                        selected_tool: None,
                    });
                }
            }
        }
        self.detect(roots)
    }
    pub fn detect(self, roots: &BTreeMap<String, PathBuf>) -> Option<Installation> {
        let inspect = |p: &Path, source| {
            self.validate(p).ok().map(|root| Installation {
                kind: self,
                root,
                source,
                selected_tool: None,
            })
        };
        if let Some(p) = roots.get(self.key()) {
            if p.is_file() {
                return self.resolve_tool(p).ok();
            }
            return inspect(p, tr("手动指定"));
        }
        for &var in self.envs() {
            if let Some(p) = env::var_os(var)
                && let Some(sdk) = inspect(Path::new(&p), var)
            {
                return Some(sdk);
            }
        }
        let home = env::home_dir();
        let mut dirs = vec![];
        match self {
            Java if cfg!(windows) => {
                if let Some(prefix) = env_dir("ProgramFiles") {
                    for dir in ["Java", "Eclipse Adoptium", "Microsoft"] {
                        dirs.extend(children(&prefix.join(dir), "jdk"));
                    }
                }
            }
            Java => {
                if let Some(home) = &home {
                    dirs.extend(children(&home.join("Library/Java/JavaVirtualMachines"), ""));
                }
                for d in ["/Library/Java/JavaVirtualMachines", "/usr/lib/jvm"] {
                    dirs.extend(children(Path::new(d), ""));
                }
            }
            C if cfg!(target_os = "macos") => {
                let platforms = "/Applications/Xcode.app/Contents/Developer/Platforms";
                dirs.push("/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk".into());
                dirs.push(Path::new(platforms).join("MacOSX.platform/Developer/SDKs/MacOSX.sdk"));
            }
            Rust => {
                let base = env::var_os("RUSTUP_HOME")
                    .map(PathBuf::from)
                    .or_else(|| home.as_ref().map(|p| p.join(".rustup")));
                if let Some(base) = base {
                    let tools = base.join("toolchains");
                    if let Ok(active) = env::var("RUSTUP_TOOLCHAIN")
                        && !active.is_empty()
                        && active
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
                        && !active.starts_with('.')
                    {
                        dirs.push(tools.join(&active));
                        dirs.extend(children(&tools, &format!("{active}-")));
                    }
                    dirs.extend(children(&tools, "stable-"));
                }
            }
            _ => {}
        }
        if let Some(s) = dirs.iter().find_map(|p| inspect(p, tr("系统安装目录"))) {
            return Some(s);
        }
        for dir in path_dirs() {
            if cfg!(target_os = "macos")
                && dir == Path::new("/usr/bin")
                && matches!(self, Java | Rust | Python)
            {
                continue;
            }
            if self
                .tools()
                .iter()
                .any(|t| HOST.candidate(&dir.join(t), false).is_some())
                && let Some(s) = inspect(&dir, "PATH")
            {
                return Some(s);
            }
        }
        let mut common = vec![];
        if self == Node
            && let Some(home) = &home
        {
            common.push(home.join(".local"));
        }
        let name = match self {
            Java => "openjdk/libexec/openjdk.jdk",
            C => "llvm",
            _ => self.key(),
        };
        if cfg!(windows) {
            if let Some(prefix) = env_dir("ProgramFiles") {
                match self {
                    Node => common.push(prefix.join("nodejs")),
                    C => common.push(prefix.join("LLVM")),
                    Php => common.push(prefix.join("PHP")),
                    Python => common.extend(children(&prefix, "Python3")),
                    _ => {}
                }
            }
            if self == Python
                && let Some(prefix) = env_dir("LOCALAPPDATA")
            {
                common.extend(children(&prefix.join("Programs/Python"), "Python3"));
            }
        } else {
            for prefix in ["/opt/homebrew", "/usr/local"] {
                common.push(Path::new(prefix).join("opt").join(name));
                common.push(PathBuf::from(prefix));
            }
        }
        if let Some(home) = home {
            match self {
                Node => common.extend(children(&home.join(".nvm/versions/node"), "v")),
                Python => common.extend(children(&home.join(".pyenv/versions"), "3.")),
                Rust => {
                    common.push(home.join(".cargo"));
                    common.push(home.join(".local/share/alula-lsp/rust"));
                }
                _ => {}
            }
        }
        if self == Python && cfg!(target_os = "macos") {
            common.push("/Library/Developer/CommandLineTools/usr".into());
        }
        common.iter().find_map(|p| inspect(p, tr("常用安装目录")))
    }
}

impl Installation {
    pub fn pinned_python_minor(&self) -> Option<u8> {
        if self.kind != Python {
            return None;
        }
        python_minor(&HOST.name(self.selected_tool.as_ref()?))
    }

    pub(super) fn tool(&self) -> Option<PathBuf> {
        if let Some(path) = &self.selected_tool {
            return HOST.executable(path).then(|| path.clone());
        }
        self.kind
            .tools()
            .iter()
            .find_map(|name| HOST.tool(&self.root, name))
    }
    pub(super) fn configure(&self, cmd: &mut Command) -> Result<()> {
        let root = &self.root;
        if let Some(tool) = self.tool() {
            let bin = tool.parent().context(tr("找不到工具链程序目录"))?;
            let path = cmd
                .get_envs()
                .find(|(k, _)| *k == "PATH")
                .and_then(|(_, v)| v.map(ToOwned::to_owned))
                .or_else(|| env::var_os("PATH"))
                .unwrap_or_default();
            cmd.env(
                "PATH",
                env::join_paths(std::iter::once(bin.to_owned()).chain(env::split_paths(&path)))?,
            );
            match self.kind {
                Python => {
                    cmd.env("PYTHON", tool);
                    if root.join("pyvenv.cfg").is_file() {
                        cmd.env("VIRTUAL_ENV", root);
                    }
                }
                Java => {
                    cmd.env("JAVA_HOME", root);
                }
                Php => {
                    cmd.env("PHP_HOME", root).env("PHP_BINARY", tool);
                }
                Rust => {
                    cmd.env("RUSTC", tool);
                    let src = root.join("lib/rustlib/src/rust/library");
                    if src.is_dir() {
                        cmd.env("RUST_SRC_PATH", src);
                    }
                }
                Node => {
                    cmd.env("NODE_HOME", root);
                }
                C => {
                    cmd.env("CC", tool);
                }
            }
        }
        if self.kind == C {
            if root.join("usr/include").is_dir() {
                cmd.env("SDKROOT", root);
            } else if root.ends_with("include") {
                cmd.env("C_INCLUDE_PATH", root);
            }
        }
        Ok(())
    }
    fn dirs(&self) -> Vec<PathBuf> {
        let p = &self.root;
        match self.kind {
            Python => {
                let lib = if let Some(minor) = self.pinned_python_minor() {
                    vec![p.join(format!("lib/python3.{minor}"))]
                } else {
                    let mut lib = children(&p.join("lib"), "python3");
                    lib.push(p.join("Lib"));
                    lib
                };
                lib.into_iter()
                    .flat_map(|d| [d.join("site-packages"), d.join("dist-packages"), d])
                    .collect()
            }
            C if p.ends_with("include") => vec![p.clone()],
            C => vec![p.join("usr/include"), p.join("include")],
            Java => vec![p.join("src/java.base"), p.join("src")],
            Php => vec![p.join("share/php"), p.join("lib/php")],
            Node if cfg!(windows) => vec![p.join("node_modules"), p.join("lib/node_modules")],
            Node => vec![p.join("lib/node_modules")],
            Rust => vec![p.join("lib/rustlib/src/rust/library")],
        }
    }
    pub(super) fn source(&self, src: &SourceId, file: &Path) -> Option<SourceId> {
        let rel = file.strip_prefix(&self.root).ok()?;
        if !source::safe(rel) || !self.dirs().iter().any(|dir| file.starts_with(dir)) {
            return None;
        }
        src.at(
            Origin::Dependency {
                root: self.root.clone(),
                module: self.kind.key().into(),
                version: "SDK".into(),
            },
            rel,
        )
        .ok()
    }
}

pub(super) fn imported(
    search: &mut Search<'_>,
    files: &[PathBuf],
    name: &str,
) -> Result<Vec<Target>> {
    let Some(sdk) = search.sdk.clone() else {
        return Ok(vec![]);
    };
    for dir in sdk.dirs() {
        for file in files {
            check_cancel(search.q.cancel)?;
            if !source::safe(file) {
                continue;
            }
            let full = dir.join(file);
            if !full.is_file() {
                continue;
            }
            let Some(id) = sdk.source(search.q.source, &full) else {
                continue;
            };
            let hits = definitions(search, id, name)?;
            if !hits.is_empty() {
                return Ok(hits);
            }
        }
    }
    Ok(vec![])
}

fn definitions(search: &mut Search<'_>, id: SourceId, name: &str) -> Result<Vec<Target>> {
    let cancel = search.q.cancel;
    let Some(doc) = search.load(&id)? else {
        return Ok(vec![]);
    };
    if !doc.text.contains(name) {
        return Ok(vec![]);
    }
    Ok(crate::document_symbols(id.path(), &doc.text, cancel)?
        .into_iter()
        .filter(|s| s.kind == SymbolKind::Definition && s.name == name)
        .filter_map(|s| {
            doc.target(
                id.clone(),
                Position {
                    row: s.line - 1,
                    byte: s.column - 1,
                },
                Evidence::Package,
            )
        })
        .collect())
}

pub(super) fn headers(search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
    let implementation = implementations::call(search);
    if implementation {
        let local = implementations::local_functions(search);
        if !local.is_empty() {
            return Ok(Some(local));
        }
    } else if search.q.intent != Intent::Declaration
        || search
            .local
            .iter()
            .any(|s| s.kind == SymbolKind::Definition && s.name == search.name)
    {
        return Ok(None);
    }
    let source = search.q.source;
    let text = search.q.text;
    let tree = crate::syntax::parse_source(source.path(), text, search.q.cancel)?;
    let root = tree.root_node();
    let name = search.name.clone();
    let start = search.start;
    let mut system = vec![];
    let mut hits = vec![];
    let mut visited = std::collections::HashSet::new();
    for node in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "preproc_include" && n.end_byte() <= start)
        .filter_map(|n| n.child_by_field_name("path"))
        .take(64)
    {
        let path = &text[node.byte_range()];
        match node.kind() {
            "system_lib_string" => system.push(PathBuf::from(path.trim_matches(['<', '>']))),
            // Retain each directly included project header.
            "string_literal" if matches!(source.origin(), Origin::Project) => {
                if let Some(file) = project_include(source, path.trim_matches('"'))
                    && LanguageId::detect(&file) == LanguageId::C
                    && visited.insert(file.clone())
                {
                    let id = source.at(Origin::Project, &file)?;
                    hits.extend(definitions(search, id, &name)?);
                }
            }
            _ => {}
        }
    }
    if hits.is_empty() {
        hits = imported(search, &system, &name)?;
    }
    if implementation {
        if source.git_path().is_some_and(is_header) {
            let local = definitions(search, source.clone(), &name)?;
            if let Some(prototype) = local
                .iter()
                .find(|t| t.position.offset(text) == Some(start))
            {
                // Follow the overload under the pointer, not every declaration
                // with this spelling in the header or one of its imports.
                hits = vec![prototype.clone()];
            } else {
                hits.extend(local);
            }
        }
        return Ok(Some(c_bodies(search, hits)?));
    }
    Ok((!hits.is_empty()).then_some(hits))
}

fn is_header(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("h" | "hpp" | "hh" | "hxx")
    )
}

// Honor local includes first. A conventional project include directory is
// useful only within the source's ancestor chain. Never guess by basename
// across independent subprojects with different headers.
fn project_include(source: &SourceId, include: &str) -> Option<PathBuf> {
    let dir = source.git_path()?.parent()?;
    let spec = Path::new(include);
    let local = imports::relative(dir, spec)?;
    if source.project_root().join(&local).is_file() {
        return Some(local);
    }
    if !source::safe(spec) {
        return None;
    }
    dir.ancestors()
        .map(|base| base.join("include").join(spec))
        .find(|p| source.project_root().join(p).is_file())
}

// Match parameter types rather than parameter names. An unnamed prototype
// parameter and its named definition must compare equal.
fn c_signature(root: tree_sitter::Node<'_>, text: &str, pos: Position) -> Option<Vec<String>> {
    let at = pos.offset(text)?;
    let name = root.named_descendant_for_byte_range(at, at + 1)?;
    let function = name.parent()?;
    if function.kind() != "function_declarator"
        || function.child_by_field_name("declarator") != Some(name)
    {
        return None;
    }
    let params = function.child_by_field_name("parameters")?;
    let mut types = vec![];
    for param in params
        .named_children(&mut params.walk())
        .filter(|p| !p.is_extra())
    {
        let mut ty = text[param.byte_range()].to_owned();
        if let Some(mut d) = param.child_by_field_name("declarator") {
            while let Some(nested) = d.child_by_field_name("declarator") {
                d = nested;
            }
            if d.kind() == "identifier" {
                ty.replace_range(
                    d.start_byte() - param.start_byte()..d.end_byte() - param.start_byte(),
                    "",
                );
            }
        }
        ty.retain(|c| !c.is_whitespace());
        types.push(ty);
    }
    if types == ["void"] {
        types.clear();
    }
    let mut decl = function.parent()?;
    let mut pointers = 0;
    while decl.kind() == "pointer_declarator" {
        pointers += 1;
        decl = decl.parent()?;
    }
    let result = decl.child_by_field_name("type")?;
    let mut result = text[result.byte_range()]
        .split_whitespace()
        .collect::<String>();
    result.push_str(&"*".repeat(pointers));
    types.push(result);
    Some(types)
}

fn c_bodies(search: &mut Search<'_>, mut hits: Vec<Target>) -> Result<Vec<Target>> {
    let cancel = search.q.cancel;
    let mut prototypes = HashMap::new();
    for t in &hits {
        let Some(path) = t.source.git_path().filter(|p| is_header(p)) else {
            continue;
        };
        let doc = &search.docs[&t.source];
        let tree = crate::syntax::parse_source(path, &doc.text, cancel)?;
        if let Some(params) = c_signature(tree.root_node(), &doc.text, t.position) {
            prototypes
                .entry(path.to_owned())
                .or_insert_with(Vec::new)
                .push(params);
        }
    }
    implementations::retain_bodies(search, &mut hits);
    prototypes.retain(|header, _| !hits.iter().any(|t| t.source.path() == header));
    if prototypes.is_empty() {
        return Ok(hits);
    }

    let name = search.name.clone();
    let mut paths = std::collections::BTreeSet::new();
    for hit in search.symbols(&name, SymbolKind::Definition)? {
        if !is_header(&hit.path) {
            paths.insert(hit.path);
        }
    }
    // Direct resolve() can run with neither a project list nor a warm index.
    if search.index.is_none() && search.files.is_empty() {
        for header in prototypes.keys() {
            paths.extend(["c", "cpp", "cc", "cxx"].map(|ext| header.with_extension(ext)));
        }
    }
    for path in paths {
        check_cancel(cancel)?;
        let id = search.q.source.at(Origin::Project, &path)?;
        let mut candidates = definitions(search, id.clone(), &name)?;
        implementations::retain_bodies(search, &mut candidates);
        if candidates.is_empty() {
            continue;
        }
        let doc = &search.docs[&id];
        let tree = crate::syntax::parse_source(&path, &doc.text, cancel)?;
        let root = tree.root_node();
        let includes = root
            .named_children(&mut root.walk())
            .filter(|n| n.kind() == "preproc_include")
            .filter_map(|n| n.child_by_field_name("path"))
            .filter(|n| matches!(n.kind(), "string_literal" | "system_lib_string"))
            .filter_map(|n| {
                let spec = doc.text[n.byte_range()].trim_matches(['"', '<', '>']);
                let header = project_include(&id, spec)?;
                Some((n.end_byte(), prototypes.get(&header)?))
            })
            .collect::<Vec<_>>();
        hits.extend(candidates.into_iter().filter(|t| {
            let Some(at) = t.position.offset(&doc.text) else {
                return false;
            };
            c_signature(root, &doc.text, t.position).is_some_and(|ty| {
                includes
                    .iter()
                    .any(|(end, decls)| *end <= at && decls.contains(&ty))
            })
        }));
    }
    Ok(hits)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn rust_discovers_user_toolchain_without_overriding_explicit_roots() {
        const KEY: &str = "ALULA_TEST_RUST_HOME";
        if let Some(home) = env::var_os(KEY) {
            let root = PathBuf::from(home).join(".local/share/alula-lsp/rust");
            assert_eq!(
                Rust.detect(&BTreeMap::new()).map(|sdk| sdk.root),
                Some(root)
            );
            let missing = BTreeMap::from([("rust".to_string(), PathBuf::from("missing"))]);
            assert!(Rust.detect(&missing).is_none());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let bin = home.join(".local/share/alula-lsp/rust/bin");
        fs::create_dir_all(&bin).unwrap();
        for tool in ["rustc", "cargo"] {
            let path = bin.join(tool);
            fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Keep PATH and toolchain changes private to this test.
        let output = Command::new(env::current_exe().unwrap())
            .args(["--exact", "navigation::sdk::tests::rust_discovers_user_toolchain_without_overriding_explicit_roots"])
            .env_clear()
            .env("PATH",home.join("bin"))
            .env("HOME",&home)
            .env(KEY,&home)
            .output().unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && log.contains("1 passed"), "{log}");
    }

    fn make_executable(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn selected_python_file_keeps_exact_version_in_shared_bin_and_venv() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for ver in ["3.11", "3.12"] {
            make_executable(&root.join(format!("bin/python{ver}")));
            fs::create_dir_all(root.join(format!("lib/python{ver}"))).unwrap();
        }
        symlink("python3.11", root.join("bin/python3")).unwrap();
        let wanted = root.join("bin/python3.12");
        let selected = Python
            .detect(&[("python".into(), wanted.clone())].into())
            .expect("versioned binary");
        assert_eq!(selected.tool().as_ref(), Some(&wanted));
        assert!(selected.dirs().contains(&root.join("lib/python3.12")));
        assert!(!selected.dirs().contains(&root.join("lib/python3.11")));
        let mut cmd = Command::new("never-run");
        selected.configure(&mut cmd).unwrap();
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == "PYTHON" && v == Some(wanted.as_os_str()))
        );
        let venv = root.join(".venv");
        fs::create_dir_all(venv.join("bin")).unwrap();
        fs::write(venv.join("pyvenv.cfg"), "version = 3.12.13").unwrap();
        let local = venv.join("bin/python");
        symlink(&wanted, &local).unwrap();
        let selected = Python
            .detect(&[("python".into(), local.clone())].into())
            .unwrap();
        assert_eq!(selected.root, venv);
        assert_eq!(selected.tool(), Some(local));
        for wrong in [
            "python3.12-config",
            "python3.12.sh",
            "python3.12x",
            "pip3",
            "python3.",
        ] {
            let path = root.join("bin").join(wrong);
            make_executable(&path);
            assert!(Python.detect(&[("python".into(), path)].into()).is_none());
        }
        fs::set_permissions(&wanted, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Python.detect(&[("python".into(), wanted)].into()).is_none());
    }

    #[test]
    fn sdk_files_resolve_through_links_and_reject_unrelated_programs() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("shared/bin")).unwrap();
        for (kind, tool) in [
            (Python, "python3.12"),
            (Node, "node"),
            (Java, "java"),
            (Php, "php"),
            (C, "gcc"),
            (Rust, "rustc"),
        ] {
            let root = base.join(tool);
            let path = root.join("bin").join(tool);
            make_executable(&path);
            if kind == Java {
                make_executable(&root.join("bin/javac"));
            }
            let alias = base.join("shared/bin").join(tool);
            symlink(&path, &alias).unwrap();
            let overrides = [(kind.key().into(), alias.clone())].into();
            let sdk = kind.detect(&overrides).unwrap_or_else(|| panic!("{tool}"));
            assert_eq!(sdk.root, root);
            assert_eq!(sdk.tool(), Some(path));
            let invalid = base.join("shared/bin/other");
            make_executable(&invalid);
            assert!(
                kind.detect(&[(kind.key().into(), invalid)].into())
                    .is_none()
            );
        }
    }

    #[test]
    fn custom_sdk_only_changes_child_environment() {
        for (kind, var) in [
            (Python, "PYTHON"),
            (Java, "JAVA_HOME"),
            (Php, "PHP_HOME"),
            (C, "CC"),
            (Rust, "RUSTC"),
            (Node, "NODE_HOME"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let bin = root.join("bin");
            fs::create_dir(&bin).unwrap();
            let key = kind.key().to_string();
            let roots = [(key, bin.clone())].into();
            assert!(kind.detect(&roots).is_none());
            let file = bin.join(kind.tools()[0]);
            fs::write(&file, b"").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            let sdk = kind.detect(&roots).unwrap();
            assert_eq!(sdk.root, root);
            let mut cmd = Command::new("unused");
            sdk.configure(&mut cmd).unwrap();
            let vars = cmd
                .get_envs()
                .map(|(k, v)| (k.to_string_lossy().to_string(), v.unwrap()))
                .collect::<HashMap<_, _>>();
            assert_eq!(env::split_paths(vars["PATH"]).next().unwrap(), bin);
            assert_eq!(
                Path::new(vars[var]),
                if matches!(kind, Python | Rust | C) {
                    &file
                } else {
                    &root
                }
            );
        }
    }
}
