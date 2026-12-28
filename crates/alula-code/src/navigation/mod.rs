//! Read-only navigation. The UI owns request lifetimes, providers only see a snapshot.
use alula_platform::i18n::tr;
mod analysis;
pub use analysis::{AnalysisCache, Scan};
pub mod config;
mod go;
pub(crate) use go::go_bindings;
pub use go::{GoMarker, go_markers};
mod ecma;
mod values;
mod vue;
pub(crate) use ecma::paths as ecma_paths;
mod implementations;
mod imports;
pub(crate) use imports::{python_files, relative, rust_files, rust_uses};
pub mod lsp;
mod modules;
pub mod sdk;
mod toolchain;
pub use modules::{GoPaths, MissingGoModule};
mod ranking;
pub use ranking::Role;
mod java;
pub(crate) mod mybatis;
mod namespaces;
pub(crate) mod php;
mod python;
mod source;
mod thrift;
use crate::{LanguageId, Symbol, SymbolIndex, SymbolKind, files::check_cancel};
use anyhow::{Context, Result, ensure};
pub use source::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Smart,
    Declaration,
    References,
    Implementations,
    /// Reverse Go method-set lookup from a concrete declaration.
    Interfaces,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Evidence {
    LanguageServer,
    File,
    Document,
    Spelling,
    Package,
    MethodSet,
    Promoted,
    PromotedPointer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub role: Role,
    pub source: SourceId,
    pub position: Position,
    pub revision: Revision,
    pub evidence: Evidence,
    pub line: String,
}
impl Target {
    pub fn verify(&self, text: &str) -> bool {
        self.position.offset(text).is_some() && self.revision == Revision::of(text)
    }
}
#[derive(Debug, Clone)]
pub struct Resolution {
    /// Attached to this query, so delayed or cancelled replies cannot relabel an earlier jump.
    pub server: Option<std::sync::Arc<lsp::Report>>,
    pub name: String,
    pub intent: Intent,
    pub targets: Vec<Target>,
    /// Read-only types supplied by JDT, without fetching unselected class files.
    pub deferred: Vec<lsp::JavaCandidate>,
    /// Presentation-only labels keyed by the final ranked candidate index.
    pub method_labels: HashMap<usize, String>,
    pub truncated: bool,
}
impl Resolution {
    pub fn candidate_count(&self) -> usize {
        self.targets.len() + self.deferred.len()
    }

    /// A spelling match or incomplete candidate list must not win a race
    /// against a starting language server.
    pub fn verified_jump(&self) -> bool {
        !self.truncated
            && self.deferred.is_empty()
            && self.intent != Intent::References
            && !self.targets.is_empty()
            && self
                .targets
                .iter()
                .all(|t| t.evidence != Evidence::Spelling)
    }
}
pub struct Query<'a> {
    pub source: &'a SourceId,
    pub text: &'a str,
    pub offset: usize,
    pub intent: Intent,
    pub cancel: &'a AtomicBool,
}

/// A provider can refine candidates, decline (generic spelling), or return an
/// authoritative empty result. Distinguishing the last two avoids false jumps.
trait Provider {
    fn refine(&self, search: &mut Search<'_>) -> Result<Option<Vec<Target>>>;
}

const MAX_FILES: usize = 192;
const MAX_COLD_FILES: usize = 8192;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const LIMIT: usize = 500;
struct Document {
    text: String,
    revision: Revision,
    lines: Vec<usize>,
}
impl Document {
    fn at_offset(&self, source: SourceId, offset: usize, evidence: Evidence) -> Option<Target> {
        let row = self
            .lines
            .partition_point(|&at| at <= offset)
            .checked_sub(1)?;
        self.target(
            source,
            Position {
                row,
                byte: offset - self.lines[row],
            },
            evidence,
        )
    }
    fn new(text: String) -> Self {
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self {
            revision: Revision::of(&text),
            text,
            lines,
        }
    }
    fn target(&self, source: SourceId, position: Position, evidence: Evidence) -> Option<Target> {
        let offset = *self.lines.get(position.row)?;
        let line = self.text.get(offset..)?.split('\n').next()?;
        line.get(position.byte..)?;
        Some(Target {
            role: Role::Definition,
            source,
            position,
            revision: self.revision,
            evidence,
            line: excerpt(line, position.byte),
        })
    }
}
// Keep the queried token in view even when a generated line starts with
// hundreds of bytes. Preserve the original UTF-8 position for navigation.
fn excerpt(line: &str, byte: usize) -> String {
    let left = &line[..byte];
    let start = left.char_indices().rev().nth(25).map_or(0, |(i, _)| i);
    let snippet = line[start..]
        .trim_start()
        .chars()
        .take(180)
        .collect::<String>();
    if start > 0 && !line[..start].trim().is_empty() {
        format!("…{snippet}")
    } else {
        snippet.trim_end().to_owned()
    }
}
struct Search<'a> {
    q: Query<'a>,
    go_paths: GoPaths,
    sdk: Option<sdk::Installation>,
    index: Option<&'a SymbolIndex>,
    lang: LanguageId,
    name: String,
    start: usize,
    local: &'a [Symbol],
    files: &'a [PathBuf],
    cold_files: HashMap<LanguageId, Rc<[&'a PathBuf]>>,
    docs: HashMap<SourceId, Document>,
    java_annotation: bool,
    java_type_package: Option<String>,
    deferred: Vec<lsp::JavaCandidate>,
    npm_packages: std::collections::BTreeSet<String>,
    factory_offset: Option<usize>,
    initializing: Vec<(SourceId, usize)>,
    value_steps: usize,
    bytes: usize,
    scan_bytes: usize,
    lsp_bytes: usize,
    oversized_target: bool,
    truncated: bool,
}
impl<'a> Search<'a> {
    fn document(
        q: Query<'a>,
        index: Option<&'a SymbolIndex>,
        files: &'a [PathBuf],
        scan_mib: u32,
    ) -> Self {
        Self {
            sdk: None,
            go_paths: Default::default(),
            lang: LanguageId::detect(q.source.path()),
            local: &[],
            java_annotation: false,
            java_type_package: None,
            deferred: Vec::new(),
            value_steps: 0,
            npm_packages: Default::default(),
            factory_offset: None,
            initializing: Vec::new(),
            files,
            cold_files: HashMap::new(),
            index,
            name: String::new(),
            start: 0,
            bytes: q.text.len(),
            scan_bytes: crate::scan_file_bytes(scan_mib),
            lsp_bytes: 0,
            oversized_target: false,
            truncated: false,
            docs: HashMap::from([(q.source.clone(), Document::new(q.text.to_owned()))]),
            q,
        }
    }

    fn exhausted(&self) -> bool {
        self.docs.len() >= MAX_FILES || self.bytes >= MAX_BYTES
    }

    fn load(&mut self, id: &SourceId) -> Result<Option<&Document>> {
        self.load_bounded(id, None)
    }

    fn load_bounded(
        &mut self,
        id: &SourceId,
        server_limit: Option<usize>,
    ) -> Result<Option<&Document>> {
        let limit = server_limit.unwrap_or(self.scan_bytes);
        check_cancel(self.q.cancel)?;
        if server_limit.is_some() && self.docs.get(id).is_some_and(|doc| doc.text.len() > limit) {
            self.oversized_target = true;
            return Ok(None);
        }
        if !self.docs.contains_key(id) {
            if self.exhausted() {
                self.truncated = true;
                return Ok(None);
            }
            let available = MAX_BYTES - self.bytes;
            let text = match id.read(available.min(limit)) {
                Ok(text) => text,
                Err(error) => {
                    if error.is::<crate::FileTooLarge>() {
                        if available < limit {
                            self.truncated = true;
                        } else if server_limit.is_some() {
                            self.oversized_target = true;
                        }
                    }
                    return Ok(None);
                }
            };
            self.bytes += text.len();
            self.docs.insert(id.clone(), Document::new(text));
        }
        Ok(self.docs.get(id))
    }
    fn symbols(&mut self, name: &str, kind: SymbolKind) -> Result<Vec<Symbol>> {
        self.symbols_for(self.lang, name, kind)
    }
    // A parent folder can contain many projects. Prefer the caller's directory,
    // then its top-level folder, without probing Git or excluding sibling trees.
    fn cold_files(&mut self, lang: LanguageId) -> Result<Rc<[&'a PathBuf]>> {
        if let Some(files) = self.cold_files.get(&lang) {
            return Ok(files.clone());
        }
        let dir = self.q.source.git_path().and_then(Path::parent);
        let top = dir.and_then(|d| d.iter().next());
        let mut groups = [Vec::new(), Vec::new(), Vec::new()];
        for path in self.files {
            check_cancel(self.q.cancel)?;
            if !lang.compatible(LanguageId::detect(path)) {
                continue;
            }
            let group = if dir.is_none() || path.parent() == dir {
                0
            } else if top.is_some_and(|d| path.starts_with(d)) {
                1
            } else {
                2
            };
            if groups[group].len() < MAX_COLD_FILES {
                groups[group].push(path);
            } else {
                self.truncated = true;
                if group == 0 {
                    break;
                }
            }
        }
        self.truncated |= groups.iter().map(Vec::len).sum::<usize>() > MAX_COLD_FILES;
        let files: Rc<[_]> = groups.into_iter().flatten().take(MAX_COLD_FILES).collect();
        self.cold_files.insert(lang, files.clone());
        Ok(files)
    }

    // Cold providers only visit the host-authorized files. Keep document
    // slots for verified candidates, and share one bounded streaming scan.
    fn visit_cold(
        &mut self,
        lang: LanguageId,
        mut visit: impl FnMut(&Path, &str) -> Result<bool>,
    ) -> Result<()> {
        let mut remaining = 64usize * 1024 * 1024;
        for &path in self.cold_files(lang)?.iter() {
            check_cancel(self.q.cancel)?;
            if remaining == 0 {
                self.truncated = true;
                break;
            }
            let source = self.q.source.at(Origin::Project, path)?;
            let Ok(text) = source.read(remaining.min(self.scan_bytes)) else {
                self.truncated = true;
                continue;
            };
            remaining -= text.len();
            if !visit(path, &text)? {
                self.truncated = true;
                break;
            }
        }
        Ok(())
    }

    fn symbols_for(
        &mut self,
        lang: LanguageId,
        name: &str,
        kind: SymbolKind,
    ) -> Result<Vec<Symbol>> {
        let Some(index) = self.index else {
            let mut hits = Vec::new();
            let cancel = self.q.cancel;
            self.visit_cold(lang, |path, text| {
                if text.contains(name) {
                    let symbols = crate::document_symbols(path, text, cancel)?;
                    hits.extend(
                        symbols
                            .into_iter()
                            .filter(|s| s.name == name && s.kind == kind),
                    );
                }
                Ok(hits.len() < LIMIT)
            })?;
            return Ok(hits);
        };
        let mut hits = index.find(name, Some(kind), LIMIT * 4 + 1)?;
        self.truncated |= hits.len() > LIMIT * 4;
        hits.retain(|s| lang.compatible(LanguageId::detect(&s.path)));
        Ok(hits)
    }
    fn generic(&mut self, local: &[Symbol]) -> Result<Vec<Target>> {
        let mut targets = Vec::new();
        let kind = match self.q.intent {
            Intent::References => SymbolKind::Reference,
            Intent::Implementations if implementations::supported(self.lang) => {
                SymbolKind::Reference
            }
            Intent::Implementations => anyhow::bail!(tr("该语言尚未提供实现分析")),
            _ => SymbolKind::Definition,
        };
        let name = self.name.clone();
        let pos = Position::at(self.q.text, self.start).unwrap();
        let hits = self.symbols(&name, kind)?;
        let mut checked = HashMap::new();
        let index = self.index;
        let current = self.q.source;
        for (s, id) in local
            .iter()
            .filter(|s| s.kind == kind && s.name == name)
            .map(|s| (s, self.q.source.clone()))
            .chain(hits.iter().filter_map(|s| {
                let id = self.q.source.at(Origin::Project, &s.path).ok()?;
                (id != *self.q.source).then_some((s, id))
            }))
            .collect::<Vec<_>>()
        {
            let p = Position {
                row: s.line.saturating_sub(1),
                byte: s.column.saturating_sub(1),
            };
            if id == *self.q.source && p == pos {
                continue;
            }
            let Some(doc) = self.load(&id)? else { continue };
            if let Some(index) = index
                && id != *current
            {
                if !checked.contains_key(&id) {
                    checked.insert(
                        id.clone(),
                        index.matches_digest(id.path(), doc.revision.bytes())?,
                    );
                }
                if !checked[&id] {
                    self.truncated = true;
                    continue;
                }
            }
            let Some(&line) = doc.lines.get(p.row) else {
                continue;
            };
            let Some(rest) = doc.text.get(line..).and_then(|text| text.get(p.byte..)) else {
                continue;
            };
            if !rest.starts_with(&name) || rest[name.len()..].starts_with(is_identifier) {
                continue;
            }
            if let Some(t) = doc.target(id, p, Evidence::Spelling) {
                targets.push(t)
            }
            if targets.len() >= LIMIT {
                self.truncated = true;
                break;
            }
        }
        if self.q.intent == Intent::Implementations {
            return implementations::explicit(self, targets);
        }
        Ok(targets)
    }
}
pub fn is_identifier(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

/// Cheap hit testing for hover and context menus. Only a syntax node can
/// confirm that the prefix belongs to an annotation rather than a comment.
pub fn java_annotation_prefix(lang: LanguageId, mut after: impl Iterator<Item = char>) -> bool {
    lang == LanguageId::Java && after.next() == Some('@') && after.next().is_some_and(is_identifier)
}

pub fn resolve(index: Option<&SymbolIndex>, q: Query<'_>) -> Result<Resolution> {
    resolve_with_files(index, q, &[])
}

pub fn resolve_with_files(
    index: Option<&SymbolIndex>,
    q: Query<'_>,
    files: &[PathBuf],
) -> Result<Resolution> {
    resolve_with_server(index, q, files, Default::default(), None)
}
pub fn resolve_with_server(
    index: Option<&SymbolIndex>,
    q: Query<'_>,
    files: &[PathBuf],
    go_overrides: [Option<PathBuf>; 3],
    server: Option<&lsp::Client>,
) -> Result<Resolution> {
    resolve_with_tools(index, q, files, go_overrides, &Default::default(), server)
}
pub fn resolve_with_tools(
    index: Option<&SymbolIndex>,
    q: Query<'_>,
    files: &[PathBuf],
    go_overrides: [Option<PathBuf>; 3],
    roots: &std::collections::BTreeMap<String, PathBuf>,
    server: Option<&lsp::Client>,
) -> Result<Resolution> {
    resolve_with_scan_limit(index, q, files, go_overrides, roots, server, 4)
}

pub fn resolve_with_scan_limit(
    index: Option<&SymbolIndex>,
    q: Query<'_>,
    files: &[PathBuf],
    go_overrides: [Option<PathBuf>; 3],
    roots: &std::collections::BTreeMap<String, PathBuf>,
    server: Option<&lsp::Client>,
    scan_mib: u32,
) -> Result<Resolution> {
    resolve_with_analysis(
        index,
        q,
        files,
        go_overrides,
        roots,
        server,
        Scan {
            mib: scan_mib,
            cache: &AnalysisCache::default(),
        },
    )
}

pub fn resolve_with_analysis(
    index: Option<&SymbolIndex>,
    mut q: Query<'_>,
    files: &[PathBuf],
    go_overrides: [Option<PathBuf>; 3],
    roots: &std::collections::BTreeMap<String, PathBuf>,
    server: Option<&lsp::Client>,
    scan: Scan<'_>,
) -> Result<Resolution> {
    check_cancel(q.cancel)?;
    ensure!(q.text.is_char_boundary(q.offset), tr("光标超出源码范围"));
    let lang = LanguageId::detect(q.source.path());
    let go_implementation =
        lang == LanguageId::Go && matches!(q.intent, Intent::Implementations | Intent::Interfaces);
    let server = server.filter(|client| client.enabled_for(q.source.path()));
    let large = q.text.len() > crate::syntax::MAX_SOURCE_BYTES;
    let early = (!large && matches!(lang, LanguageId::Java | LanguageId::Thrift))
        .then(|| scan.cache.analyze(q.source, q.text, q.cancel))
        .transpose()?;
    let root = early
        .as_ref()
        .and_then(|a| a.tree.as_ref())
        .map(|t| t.root_node());
    // The caret on either side of '@' must reach the same type, even for
    // @pkg.Annotation. Keep the original position for navigation history.
    if lang == LanguageId::Java
        && let Some(name) = root.and_then(|node| java::annotation_name(node, q.offset))
    {
        q.offset = name
            .child_by_field_name("name")
            .unwrap_or(name)
            .start_byte();
    }
    // Component tags, bound attributes and module paths can contain '-' or
    // '/'. Use the actual span under the pointer without changing other languages.
    let component = (lang == LanguageId::Vue && !large)
        .then(|| crate::vue::Component::parse(q.text, q.cancel))
        .transpose()?;
    let site = component.as_ref().and_then(|doc| doc.at(q.offset));
    let include = root
        .filter(|_| lang == LanguageId::Thrift)
        .and_then(|node| thrift::include_at(node, q.offset));
    let (start, end) = if let Some((start, end)) = include {
        (start, end)
    } else if let Some(site) = site {
        (site.at, site.at + site.name.len())
    } else {
        (
            q.text[..q.offset].trim_end_matches(is_identifier).len(),
            q.text.len() - q.text[q.offset..].trim_start_matches(is_identifier).len(),
        )
    };
    ensure!(
        end > start && end - start <= 1024,
        tr("请将光标放在标识符上")
    );
    let name = q.text[start..end].to_string();
    if let Some(index) = index {
        index.check_root(q.source.project_root())?
    }
    // Very large generated files can be served without building a second
    // in-process syntax tree. Keep the parser and background index bounded.
    if large {
        ensure!(server.is_some(), tr("文件超过 8 MiB，请开启 LSP 后跳转"));
    }
    if !large
        && lang == LanguageId::Php
        && name.starts_with('$')
        && let Some(result) = php::local_variable(&q, start, &name)?
    {
        return Ok(result);
    }
    let analysis = if let Some(early) = early {
        early
    } else if large || component.is_some() {
        analysis::Analysis::default()
    } else {
        scan.cache.analyze(q.source, q.text, q.cancel)?
    };
    let local = analysis.symbols;
    let java_tree = analysis.tree.as_ref().filter(|_| lang == LanguageId::Java);
    let pos = Position::at(q.text, start).context("invalid source position")?;
    let script_root = analysis
        .tree
        .as_ref()
        .filter(|_| lang.compatible(LanguageId::JavaScript))
        .map(|t| t.root_node())
        .or_else(|| component.as_ref().map(|c| c.script.root_node()));
    let script_kind = script_root
        .map(|root| ecma::symbol(root, q.text, start, end, lang, q.cancel))
        .transpose()?
        .flatten();
    let current = script_kind
        .filter(|k| *k == SymbolKind::Definition)
        .or_else(|| {
            local
                .iter()
                .find(|s| s.name == name && s.line == pos.row + 1 && s.column == pos.byte + 1)
                .map(|s| s.kind)
        })
        .or_else(|| site.map(|s| s.kind()))
        .or_else(|| include.map(|_| SymbolKind::Reference))
        .or(script_kind);
    if q.intent == Intent::Interfaces {
        ensure!(
            lang == LanguageId::Go && current == Some(SymbolKind::Definition),
            tr("请在 Go 具体类型或方法的声明处查找接口")
        );
    }
    // A user-provided server can support languages without a bundled parser.
    let custom = server.is_some_and(|c| c.config().language_for(q.source.path()).is_some())
        && (q.source.git_path().is_some() || q.source.virtual_uri().is_some());
    let vue_script = lang == LanguageId::Vue && !custom;
    let smart = q.intent == Intent::Smart;
    if smart {
        // JS marks local import aliases as definitions. On a package binding
        // a smart click should continue into the package, just like a use.
        let package_binding = vue_script
            && server.is_some()
            && component.as_ref().zip(site).is_some_and(|(doc, site)| {
                doc.import_at(site.at)
                    && doc
                        .module_specifier(site)
                        .is_some_and(|spec| !ecma::project_spec(spec))
            });
        q.intent = if current == Some(SymbolKind::Definition) && !package_binding {
            Intent::References
        } else {
            Intent::Declaration
        };
    }
    let mut search = Search::document(q, index, files, scan.mib);
    search.sdk = sdk::Kind::for_language(lang)
        .and_then(|k| k.for_project(roots, Some(search.q.source.project_root())));
    if lang == LanguageId::Go {
        search.go_paths = GoPaths::detect(Some(search.q.source), go_overrides);
    }
    search.local = &local;
    search.name = name.clone();
    search.start = start;
    search.lsp_bytes = server.map_or(0, lsp::Client::file_limit_bytes);
    if server.is_some()
        && !custom
        && search.q.intent != Intent::References
        && let Some(root) = script_root
    {
        search.factory_offset = ecma::factory_offset(root, search.q.text, start, end);
    }
    // Java servers do not model MyBatis resource bindings. Prefer exact
    // mappings for mapper declarations, XML links and explicit doc links.
    let java_link = if let Some(tree) = java_tree {
        java::link(&mut search, tree.root_node(), smart, current.is_some())?
    } else {
        java::Link::None
    };
    search.java_annotation = matches!(java_link, java::Link::Annotation { .. });
    if !custom
        && search.q.intent == Intent::Implementations
        && server.is_some_and(|client| client.defer_java_types)
        && let Some(tree) = java_tree
    {
        search.java_type_package = java::implementation_package(tree.root_node(), &search);
    }
    let (linked, java_link) = match java_link {
        java::Link::Direct(hits) => (Some(hits), java::Link::None),
        link if !large && lang == LanguageId::Xml && !custom => {
            (mybatis::from_xml(&mut search)?, link)
        }
        link if !large && current.is_none() && lang.compatible(LanguageId::JavaScript) => {
            (vue::from_import(&mut search)?, link)
        }
        link => (None, link),
    };
    ensure!(
        linked.is_some() || current.is_some() || custom || large,
        tr("当前位置没有可导航的符号")
    );
    let mut report = None;
    // Keep Vue's component bindings (including mixins, stores and template
    // locals) authoritative. A user-defined server still owns the raw SFC.
    let preferred = linked.or_else(|| {
        server
            .filter(|_| !vue_script)
            .and_then(|client| client.navigate(&mut search, &mut report, roots, None))
    });
    check_cancel(search.q.cancel)?;
    if current.is_none()
        && preferred.is_none()
        && let Some(server) = server
    {
        if large && report.is_none() {
            anyhow::bail!(tr("此文件超过 8 MiB，当前语言无可用的 LSP"));
        }
        anyhow::bail!("{} · {}", name, server.status());
    }
    let refined = if preferred.is_some() {
        preferred
    } else if let Some(component) = component.as_ref() {
        let root = component.script.root_node();
        if let Some(targets) = ecma::component_member(&mut search, root, site.is_none())? {
            Some(targets)
        } else if let Some(site) = site {
            Some(vue::targets(&mut search, component, site, smart)?)
        } else {
            Some(vec![])
        }
    } else {
        match lang {
            LanguageId::C => sdk::headers(&mut search)?,
            LanguageId::Thrift if !large => thrift::refine(
                &mut search,
                analysis
                    .tree
                    .as_ref()
                    .context("Thrift parser unavailable")?,
                current,
                include.is_some(),
            )?,
            LanguageId::Go => go::Go { smart }.refine(&mut search)?,
            LanguageId::Java => java_link.fallback(&mut search)?,
            LanguageId::Php => php::refine(&mut search)?,
            LanguageId::Rust => imports::Imports.refine(&mut search)?,
            LanguageId::JavaScript | LanguageId::TypeScript | LanguageId::Tsx => ecma::refine(
                &mut search,
                script_root.context("script parser unavailable")?,
            )?,
            LanguageId::Python => match python::refine(&mut search)? {
                Some(found) => Some(found),
                None => imports::Imports.refine(&mut search)?,
            },
            _ => None,
        }
    };
    let mut targets = match refined {
        Some(found) => found,
        None => search.generic(&local)?,
    };
    // A bare module's local import is a useful offline destination, but not
    // the definition in the package. Keep it if the server cannot do better.
    if vue_script
        && let (Some(client), Some(doc)) = (server, component.as_ref())
        && search.q.intent != Intent::References
        && targets.iter().all(|t| {
            t.source == *search.q.source
                && t.position
                    .offset(search.q.text)
                    .is_some_and(|at| doc.import_at(at))
        })
    {
        if let Some(spec) = site.and_then(|s| doc.module_specifier(s))
            && let Some(target) = ecma::npm::component(&mut search, spec)?
        {
            targets = vec![target];
        } else if let Some(script) = doc.script_document(search.start)
            && let Some(found) = client.navigate(&mut search, &mut report, roots, Some(&script))
        {
            targets = found;
        }
    }
    if targets.is_empty()
        && !custom
        && !search.truncated
        && let (Some(client), Some(reply)) = (server, report.as_mut())
        && reply.phase == lsp::Phase::Empty
        && let Some(package) = ecma::npm::missing(&search)
    {
        client.missing_package(reply, package);
    }
    let mut seen = std::collections::HashSet::new();
    targets.retain(|t| {
        (!go_implementation || t.source != *search.q.source || t.position != pos)
            && seen.insert((t.source.clone(), t.position.row, t.position.byte))
    });
    if lang == LanguageId::Go && !go_implementation {
        go::declaration_roles(&search, &mut targets);
    }
    ranking::rank(&mut targets, search.q.source, search.q.intent);
    let method_labels = outline::method_labels(&search, &targets);
    check_cancel(search.q.cancel)?;
    Ok(Resolution {
        server: report,
        deferred: search.deferred,
        method_labels,
        name,
        intent: search.q.intent,
        targets,
        truncated: search.truncated,
    })
}

pub fn open_index(path: &Path, root: &Path) -> Result<SymbolIndex> {
    SymbolIndex::open_snapshot(path, root)
}

/// Convert a saved project position into a new, revision-checked target.
/// Never search outside the original document or guess between repeated lines.
pub fn line_digest(line: &str) -> [u8; 32] {
    Revision::of(line.trim_end_matches('\r')).to_array()
}

pub fn restore_line(
    source: SourceId,
    text: &str,
    at: Position,
    digest: [u8; 32],
) -> Result<Target> {
    ensure!(source.git_path().is_some(), tr("仅支持项目文件书签"));
    let mut found = None;
    let mut ambiguous = false;
    for (row, line) in text.split('\n').enumerate() {
        if line_digest(line) != digest {
            continue;
        }
        let position = Position { row, byte: at.byte };
        if !line.is_char_boundary(at.byte) {
            continue;
        }
        if row == at.row {
            found = Some((position, line));
            ambiguous = false;
            break;
        }
        ambiguous |= found.is_some();
        found = Some((position, line));
    }
    ensure!(!ambiguous, tr("书签位置已移动，存在多个相同行"));
    let (position, line) = found.context(tr("书签所在行已被修改"))?;
    Ok(Target {
        role: Role::Definition,
        source,
        position,
        evidence: Evidence::Document,
        revision: Revision::of(text),
        line: line.trim().chars().take(160).collect(),
    })
}

mod outline;
pub use outline::{
    OutlineItem, OutlineKind, OutlineSnapshot, markdown_heading, outline, outline_items,
    outline_snapshot,
};

#[test]
fn candidate_excerpt_centers_a_late_utf8_token() {
    let mut line = tr("变量").repeat(270);
    let pos = line.len();
    line.push_str(" 关键方法(参数)");
    assert!(excerpt(&line, pos + 1).contains("关键方法"));
    assert_eq!(excerpt("   fn test()  ", 6), "fn test()");
}
