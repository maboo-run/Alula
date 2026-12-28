use alula_platform::fs::{BatchReader, FileStamp};
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
};

#[derive(Clone, Debug)]
pub struct SearchOptions {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_results: usize,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub scope: FileScope,
    pub git_executable: Option<PathBuf>,
    /// Share only within one interactive search. No source contents are retained.
    pub cache: Option<SearchCache>,
    pub text_index: Option<crate::TextIndex>,
}

const MAX_WORKERS: usize = 8;
const MAX_STAMPS: usize = 262_144;

/// A file that lacked a literal cannot contain a longer literal starting
/// with it. Always validate the file identity and timestamps before skipping.
#[derive(Clone, Default)]
pub struct SearchCache(Arc<Mutex<Misses>>);

impl std::fmt::Debug for SearchCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SearchCache")
    }
}

#[derive(Default)]
struct Misses {
    query: String,
    case_sensitive: bool,
    // Most files are ruled out by the text index. Only live reads that
    // missed need a second stamp for prefix refinement.
    files: Vec<Option<Box<Miss>>>,
}

struct Miss {
    stamp: FileStamp,
    prefix_bytes: usize,
}

impl Misses {
    fn prepare(&mut self, query: &str, case_sensitive: bool, count: usize) {
        if case_sensitive != self.case_sensitive {
            self.files.clear();
        } else if !query.starts_with(&self.query) {
            // Backspacing or correcting a suffix only invalidates misses
            // established beyond the part the two queries still share.
            let shared = query
                .bytes()
                .zip(self.query.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            if shared == 0 {
                self.files.clear();
            } else {
                for slot in &mut self.files {
                    if slot.as_ref().is_some_and(|m| m.prefix_bytes > shared) {
                        *slot = None;
                    }
                }
            }
        }
        self.query.clear();
        self.query.push_str(query);
        self.case_sensitive = case_sensitive;
        let len = count.min(MAX_STAMPS);
        self.files
            .reserve_exact(len.saturating_sub(self.files.len()));
        self.files.resize_with(len, || None);
    }
}

/// Restricts only searches, never the inventory used for indexing or navigation.
#[derive(Clone, Debug, Default)]
pub struct FileScope {
    include: globset::GlobSet,
    exclude: globset::GlobSet,
}

impl FileScope {
    pub fn parse(value: &str) -> Result<Self> {
        let mut include = globset::GlobSet::builder();
        let mut exclude = globset::GlobSet::builder();
        for part in value
            .split([',', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (builder, path) = match part.strip_prefix('!') {
                Some(path) => (&mut exclude, path.trim_start()),
                None => (&mut include, part),
            };
            let name = path.trim_end_matches('/');
            ensure!(!name.is_empty(), tr("请在文件范围中填写文件名或目录"));
            // A basename matches at any depth. Paths are relative to the project.
            let prefix = if name.contains('/') { "" } else { "**/" };
            let suffix = if path.ends_with('/') { "/**" } else { "" };
            let pattern = format!(
                "{prefix}{}{suffix}",
                name.trim_start_matches("./").trim_start_matches('/')
            );
            builder.add(
                globset::GlobBuilder::new(&pattern)
                    .literal_separator(true)
                    .build()
                    .with_context(|| tf!("文件范围无效：{part}", "Invalid file scope: {part}"))?,
            );
        }
        Ok(Self {
            include: include.build()?,
            exclude: exclude.build()?,
        })
    }

    pub(crate) fn contains(&self, path: &Path) -> bool {
        (self.include.is_empty() || self.include.is_match(path))
            && (self.exclude.is_empty() || !self.exclude.is_match(path))
    }
}

/// Project, preview, source and Diff all match the original UTF-8 bytes.
pub fn search_pattern(
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
) -> Result<regex::Regex> {
    let mut pattern = if regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| {
            anyhow::anyhow!(tf!(
                "搜索表达式无效：{}",
                "Invalid search expression: {}",
                e.to_string().lines().last().unwrap_or_default()
            ))
        })
}

pub fn scan_file_bytes(mib: u32) -> usize {
    (mib.clamp(1, 8) as usize * 1024 * 1024).min(crate::syntax::MAX_SOURCE_BYTES)
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            max_files: 25_000,
            max_file_bytes: scan_file_bytes(4),
            max_results: 500,
            case_sensitive: true,
            whole_word: false,
            regex: false,
            scope: FileScope::default(),
            git_executable: None,
            cache: None,
            text_index: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HitKind {
    Path,
    Definition,
    Reference,
    Comment,
}

// Use the original UTF-8 position, before clipping the snippet or converting
// columns to characters. Strings containing comment markers stay searchable.
fn hit_kind(tree: Option<&tree_sitter::Tree>, row: usize, byte: usize) -> HitKind {
    let at = tree_sitter::Point::new(row, byte);
    let mut node = tree.and_then(|tree| tree.root_node().named_descendant_for_point_range(at, at));
    while let Some(n) = node {
        if n.kind().contains("comment") {
            return HitKind::Comment;
        }
        node = n.parent();
        if let Some(parent) = node
            && parent.child_by_field_name("name") == Some(n)
            && matches!(
                parent.kind(),
                "function_item"
                    | "function_definition"
                    | "function_declaration"
                    | "method_declaration"
                    | "method_definition"
                    | "class_definition"
                    | "class_declaration"
                    | "struct_item"
                    | "trait_item"
                    | "enum_item"
                    | "type_item"
                    | "type_spec"
                    | "interface_declaration"
                    | "type_alias_declaration"
                    | "const_item"
                    | "const_spec"
                    | "var_spec"
                    | "variable_declarator"
                    | "function_signature_item"
                    | "method_signature"
                    | "method_elem"
                    | "constructor_declaration"
                    | "field_declaration"
            )
        {
            return HitKind::Definition;
        }
    }
    HitKind::Reference
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHit {
    pub kind: HitKind,
    /// Zero-based UTF-8 column on the original line, independent of snippet clipping.
    pub byte: usize,
    /// File-name hits have no content snapshot. Content and definitions do.
    pub revision: Option<crate::navigation::Revision>,
    pub path: PathBuf,
    /// One-based line number.
    pub line: usize,
    /// One-based character column.
    pub column: usize,
    pub text: String,
    /// UTF-8 byte range of this occurrence in the bounded snippet.
    pub matched: std::ops::Range<usize>,
}

pub(crate) fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "operation cancelled");
    Ok(())
}

pub fn list_files(root: &Path, limit: usize) -> Result<Vec<PathBuf>> {
    let options = SearchOptions {
        max_files: limit,
        ..Default::default()
    };
    Ok(scan_files(root, &options, &AtomicBool::new(false))?.0)
}

/// Returns paths plus whether the listing reached EOF without truncation.
fn scan_files(
    root: &Path,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<(Vec<PathBuf>, bool)> {
    let mut files = Vec::new();
    let mut scan = FileScan::new(root, options, cancel)?;
    if !options.scope.include.is_empty() || !options.scope.exclude.is_empty() {
        scan.paths.retain(|path| options.scope.contains(path));
    }
    let complete = scan.visit(|path, _| {
        files.push(path);
        Ok(())
    })?;
    Ok((files, complete))
}

/// Collect Git paths before taking the database write lock. Open regular
/// files one at a time so the index can read the very handle we validated.
pub(crate) struct FileScan<'a> {
    root: &'a Path,
    cancel: &'a AtomicBool,
    paths: Vec<PathBuf>,
    limit: usize,
}

impl<'a> FileScan<'a> {
    pub fn new(root: &'a Path, options: &SearchOptions, cancel: &'a AtomicBool) -> Result<Self> {
        check_cancel(cancel)?;
        let paths = std::thread::scope(|scope| {
            let (finished, done) = mpsc::channel::<()>();
            let token = alula_core::CancellationToken::default();
            let worker_token = token.clone();
            scope.spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    done.recv_timeout(std::time::Duration::from_millis(10))
                {
                    if cancel.load(Ordering::Relaxed) {
                        worker_token.cancel();
                        break;
                    }
                }
            });
            let result =
                alula_core::Repository::files_at(root, options.git_executable.clone(), token);
            drop(finished);
            result
        })?;
        Ok(Self {
            root,
            cancel,
            paths,
            limit: options.max_files,
        })
    }

    /// The budget counts regular files including non-source files. Only a
    /// complete inventory allows removal of paths the visitor didn't see.
    pub fn visit(self, mut visit: impl FnMut(PathBuf, File) -> Result<()>) -> Result<bool> {
        let mut remaining = self.limit;
        for path in self.paths {
            check_cancel(self.cancel)?;
            let Ok(file) = open_regular(self.root, &path) else {
                continue;
            };
            if remaining == 0 {
                return Ok(false);
            }
            remaining -= 1;
            visit(path, file)?;
        }
        Ok(true)
    }
}

pub(crate) fn open_regular(root: &Path, path: &Path) -> Result<File> {
    Ok(alula_platform::fs::open_file(root, path)?)
}

fn validate_project_path(path: &Path) -> Result<()> {
    ensure!(
        path.components()
            .all(|c| matches!(c,Component::Normal(n) if !n.eq_ignore_ascii_case(".git"))),
        tr("请输入项目内的相对路径，不能包含上级目录或 .git")
    );
    Ok(())
}

/// Create only the final component, without replacing an existing entry.
pub fn create_project_folder(root: &Path, path: &Path) -> Result<()> {
    validate_project_path(path)?;
    match alula_platform::fs::create_dir(root, path) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!(tr("该名称已存在，请更换文件夹名"))
        }
        other => other.context(tr("无法创建文件夹")),
    }
}

pub fn rename_project_file(root: &Path, old: &Path, new: &Path) -> Result<()> {
    validate_project_path(old)?;
    validate_project_path(new)?;
    match alula_platform::fs::rename_file(root, old, new) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!(tr("该名称已存在，请更换文件名"))
        }
        other => Ok(other?),
    }
}

pub fn create_project_file(root: &Path, path: &Path) -> Result<()> {
    create_project_file_with_bytes(root, path, &[])
}

/// Create exclusively through the same checked parent descriptors as new documents.
pub fn create_project_file_with_bytes(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::{ErrorKind, Write};
    validate_project_path(path)?;
    match alula_platform::fs::create_file(root, path) {
        Ok(mut file) => Ok(file.write_all(bytes)?),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            Err(e).context(tr("该名称已存在，请更换文件名"))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => bail!(tr("目录不存在，请选择已有目录")),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug)]
pub struct FileTooLarge(pub usize);
impl std::fmt::Display for FileTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const MIB: usize = 1024 * 1024;
        if self.0 >= MIB && self.0.is_multiple_of(MIB) {
            f.write_str(&tf!(
                "文件超过 {} MiB 读取上限",
                "File exceeds the {} MiB read limit",
                self.0 / MIB
            ))
        } else {
            f.write_str(&tf!(
                "文件超过读取上限（{} 字节）",
                "File exceeds the read limit ({} bytes)",
                self.0
            ))
        }
    }
}
impl std::error::Error for FileTooLarge {}

/// Use the same no-follow traversal as the reader, including for metadata probes.
pub fn project_file_metadata(root: &Path, path: &Path) -> Result<std::fs::Metadata> {
    Ok(open_regular(root, path)?.metadata()?)
}

pub fn read_file_bytes(root: &Path, path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    let file = open_regular(root, path).with_context(|| format!("opening {}", path.display()))?;
    read_bytes(file, max_bytes)
}

fn read_bytes(file: File, max_bytes: usize) -> Result<Vec<u8>> {
    let length = file.metadata()?.len();
    let mut bytes = Vec::new();
    read_into(file, length, max_bytes, &mut bytes)?;
    Ok(bytes)
}

pub(crate) fn read_into(
    file: File,
    length: u64,
    max_bytes: usize,
    bytes: &mut Vec<u8>,
) -> Result<()> {
    ensure!(length <= max_bytes as u64, FileTooLarge(max_bytes));
    // One spare byte lets read_to_end check EOF without growing small buffers.
    bytes.clear();
    bytes.reserve((length as usize).min(64 * 1024) + 1);
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(bytes)?;
    ensure!(bytes.len() <= max_bytes, FileTooLarge(max_bytes));
    Ok(())
}
pub fn read_text(root: &Path, path: &Path, max_bytes: usize) -> Result<String> {
    let file = open_regular(root, path).with_context(|| format!("opening {}", path.display()))?;
    read_open_text(file, max_bytes)
}

pub(crate) fn read_open_text(file: File, max_bytes: usize) -> Result<String> {
    let bytes = read_bytes(file, max_bytes)?;
    ensure!(!bytes.contains(&0), "binary file");
    String::from_utf8(bytes).context("file is not UTF-8")
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchReport {
    pub hits: Vec<SearchHit>,
    pub result_limit_reached: bool,
    pub file_limit_reached: bool,
}

pub fn search(
    root: &Path,
    query: &str,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<Vec<SearchHit>> {
    Ok(search_with_status(root, query, options, cancel)?.hits)
}

pub fn search_with_status(
    root: &Path,
    query: &str,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<SearchReport> {
    check_cancel(cancel)?;
    if query.is_empty() {
        return Ok(SearchReport::default());
    }
    let (files, complete) = scan_files(root, options, cancel)?;
    let mut report = search_listed(root, &files, query, options, cancel)?;
    report.file_limit_reached |= !complete;
    Ok(report)
}

pub(crate) fn search_listed(
    root: &Path,
    files: &[PathBuf],
    query: &str,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<SearchReport> {
    let pattern = search_pattern(
        query,
        options.case_sensitive,
        options.whole_word,
        options.regex,
    )?;
    // Regex anchors must see individual lines, including CRLF.
    let literal = (!options.regex).then_some(query);
    scan_listed(
        root,
        files,
        options,
        cancel,
        literal,
        move |path, text, hits| {
            let mut revision = None;
            let mut syntax = None;
            for (line, content) in text.lines().enumerate() {
                check_cancel(cancel)?;
                let mut previous_end = 0;
                let mut column = 1;
                for m in pattern.find_iter(content).filter(|m| !m.is_empty()) {
                    check_cancel(cancel)?;
                    column += content[previous_end..m.start()].chars().count();
                    let (snippet, matched) = snippet(content, m.start(), m.end());
                    let tree = syntax.get_or_insert_with(|| {
                        crate::syntax::parse_source(path, text, cancel).ok()
                    });
                    hits.push(SearchHit {
                        kind: hit_kind(tree.as_ref(), line, m.start()),
                        byte: m.start(),
                        revision: Some(
                            *revision.get_or_insert_with(|| crate::navigation::Revision::of(text)),
                        ),
                        path: path.to_owned(),
                        line: line + 1,
                        column,
                        text: snippet,
                        matched,
                    });
                    if hits.len() > options.max_results {
                        return Ok(());
                    }
                    column += content[m.start()..m.end()].chars().count();
                    previous_end = m.end();
                }
            }
            Ok(())
        },
    )
}

pub(crate) fn scan_listed(
    root: &Path,
    files: &[PathBuf],
    options: &SearchOptions,
    cancel: &AtomicBool,
    literal: Option<&str>,
    visit: impl FnMut(&Path, &str, &mut Vec<SearchHit>) -> Result<()> + Clone + Send + Sync,
) -> Result<SearchReport> {
    // Apply the caller's budget to the requested scope, not to the first
    // repositories in the alphabetically sorted project tree.
    let mut paths = Vec::with_capacity(files.len().min(options.max_files));
    let mut report = SearchReport::default();
    // Both project inventories are sorted. Merge them on the search worker
    // only when the file list changed. New paths have no filter.
    let mut previous = options
        .text_index
        .as_ref()
        .and_then(crate::TextIndex::inventory)
        .filter(|old| !std::ptr::eq(*old, files))
        .map(|old| old.iter().enumerate().peekable());
    for (position, path) in files.iter().enumerate() {
        check_cancel(cancel)?;
        if options.scope.contains(path) {
            if paths.len() == options.max_files {
                report.file_limit_reached = true;
                break;
            }
            let slot = if let Some(old) = &mut previous {
                while old.next_if(|(_, p)| *p < path).is_some() {}
                old.next_if(|(_, p)| *p == path)
                    .map_or(usize::MAX, |(i, _)| i)
            } else {
                position
            };
            paths.push((slot, path.as_path()));
        }
    }

    // Prefilter raw bytes before decoding an entire document. Keep Unicode
    // case folding, then check whole-word boundaries on the actual lines.
    let probe = options
        .text_index
        .as_ref()
        .map(|index| index.probe(literal, options.case_sensitive));
    let filter = literal
        .map(|word| {
            regex::bytes::RegexBuilder::new(&regex::escape(word))
                .case_insensitive(!options.case_sensitive)
                .build()
        })
        .transpose()?;
    // If a cancelled query is still winding down, don't wait for its cache.
    let mut cache = literal.and_then(|word| {
        let mut cache = options.cache.as_ref()?.0.try_lock().ok()?;
        cache.prepare(word, options.case_sensitive, paths.len());
        Some(cache)
    });
    let mut stamps = cache
        .as_mut()
        .map(|c| c.files.as_mut_slice())
        .unwrap_or_default();

    // Give each worker a contiguous batch of siblings and their own stamp
    // slots. Reassign work between batches so a large repo cannot stall the rest.
    let batch_size = if probe.is_some() && paths.len() >= 4096 {
        // Avoid loading one bitmap block into several neighboring workers.
        crate::text_index::BATCH
    } else {
        (options.max_results / 2).clamp(32, 256)
    };
    let batches = Mutex::new(
        paths
            .chunks(batch_size)
            .enumerate()
            .map(move |(index, batch)| {
                let len = stamps.len().min(batch.len());
                let (slots, tail) = std::mem::take(&mut stamps).split_at_mut(len);
                stamps = tail;
                (index, batch, slots)
            }),
    );
    let count = AtomicUsize::new(0);
    let run = || -> Result<Vec<(usize, Vec<SearchHit>)>> {
        let mut reader = BatchReader::new(root);
        let mut page = crate::text_index::Page::default();
        let mut bytes = Vec::new();
        let mut groups = Vec::new();
        let mut visit = visit.clone();
        let filter = filter.clone();
        while count.load(Ordering::Relaxed) <= options.max_results {
            check_cancel(cancel)?;
            let Some((index, batch, slots)) = batches.lock().unwrap().next() else {
                break;
            };
            let mut hits = Vec::new();
            for (slot, &(position, path)) in batch.iter().enumerate() {
                check_cancel(cancel)?;
                let entry = slots.get_mut(slot);
                let miss = entry
                    .as_deref()
                    .and_then(Option::as_ref)
                    .map(|m| &m.stamp)
                    .or_else(|| probe.as_ref()?.miss(position, &mut page));
                if let Some(stamp) = miss
                    && reader.unchanged(path, stamp)
                {
                    continue;
                }
                let Ok((file, stamp)) = reader.open(path) else {
                    continue;
                };
                if stamp.size() > options.max_file_bytes as u64
                    || read_into(file, stamp.size(), options.max_file_bytes, &mut bytes).is_err()
                {
                    continue;
                }
                if filter.as_ref().is_some_and(|re| !re.is_match(&bytes)) || bytes.contains(&0) {
                    if let (Some(entry), Some(word)) = (entry, literal) {
                        *entry = Some(Box::new(Miss {
                            stamp,
                            prefix_bytes: word.len(),
                        }));
                    }
                    continue;
                }
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    visit(path, text, &mut hits)?;
                    if hits.len() > options.max_results {
                        break;
                    }
                }
            }
            if !hits.is_empty() {
                count.fetch_add(hits.len(), Ordering::Relaxed);
                groups.push((index, hits));
            }
        }
        Ok(groups)
    };

    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(paths.len().div_ceil(512).clamp(1, MAX_WORKERS));
    let mut groups = std::thread::scope(|scope| -> Result<_> {
        let tasks: Vec<_> = (1..workers).map(|_| scope.spawn(run)).collect();
        let mut groups = run()?;
        for task in tasks {
            groups.extend(task.join().expect("project search worker")?);
        }
        Ok(groups)
    })?;
    check_cancel(cancel)?;
    // Batches already assigned when we hit the cap must finish. Sorting
    // those batches preserves the first result, preview and exact limit.
    groups.sort_unstable_by_key(|(index, _)| *index);
    report.result_limit_reached = count.into_inner() > options.max_results;
    report.hits = groups
        .into_iter()
        .flat_map(|(_, hits)| hits)
        .take(options.max_results)
        .collect();
    Ok(report)
}

/// Keep source context bounded even for minified files.
fn snippet(line: &str, start: usize, end: usize) -> (String, std::ops::Range<usize>) {
    const CONTEXT: usize = 100;
    const MATCH: usize = 256;
    let first = line[..start]
        .char_indices()
        .rev()
        .nth(CONTEXT - 1)
        .map_or(0, |(i, _)| i);
    let last = line[start..end].char_indices().nth(MATCH).map_or_else(
        || {
            line[end..]
                .char_indices()
                .nth(CONTEXT)
                .map_or(line.len(), |(i, _)| end + i)
        },
        |(i, _)| start + i,
    );
    let mut text = String::new();
    if first != 0 {
        text.push('…');
    }
    let matched = (text.len() + start - first)..(text.len() + end.min(last) - first);
    text.push_str(&line[first..last]);
    if last != line.len() {
        text.push('…');
    }
    (text, matched)
}
