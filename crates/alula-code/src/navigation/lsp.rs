//! Optional local stdio client. The caller owns its lifetime. Reuse a running
//! server only within one project, language and toolchain.
use alula_platform::i18n::tr;
use alula_platform::tf;
mod dependencies;
pub mod editing;
mod java_candidates;
pub use dependencies::{Program, inspect};
pub use java_candidates::JavaCandidate;
mod memory;
mod node;
mod virtual_documents;
use super::*;
use alula_platform::process::ProcessGroup;
use anyhow::bail;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use toolchain::HOST;
use url::Url;

pub fn file_bytes(mib: u32) -> usize {
    mib.clamp(1, 16) as usize * 1024 * 1024
}

pub const MIN_MIB: u32 = 256;
pub const MAX_MIB: u32 = 16384;

pub const SERVERS: [(&str, &str, &str); 9] = [
    ("go", "Go", "gopls"),
    ("rust", "Rust", "rust-analyzer"),
    ("python", "Python", "pyright-langserver --stdio"),
    ("c", "C", "clangd"),
    (
        "typescript",
        "TypeScript / TSX",
        "typescript-language-server --stdio",
    ),
    (
        "javascript",
        "JavaScript / JSX",
        "typescript-language-server --stdio",
    ),
    (
        "java",
        "Java",
        "jdtls --jvm-arg=-Xms64m --jvm-arg=-Xmx768m --jvm-arg=-XX:+UseSerialGC",
    ),
    ("php", "PHP", "intelephense --stdio"),
    ("vue", "Vue 2 / Vue 3", "typescript-language-server --stdio"),
];

/// Use the same heap setting in Settings, the file picker and the launcher.
pub fn default_command(template: &str, mib: u32) -> std::borrow::Cow<'_, str> {
    if template.starts_with("jdtls ") {
        let heap = mib.clamp(MIN_MIB, MAX_MIB) * 3 / 8;
        let mut command = template.replace("-Xmx768m", &format!("-Xmx{heap}m"));
        // Eclipse's background scan can hold up Maven import for minutes
        // while probing legacy macOS Java plug-ins. Keep the launch VM.
        if cfg!(target_os = "macos") {
            command.push_str(" --jvm-arg=-DDetectVMInstallationsJob.disabled=true");
        }
        command.into()
    } else {
        template.into()
    }
}

/// Replace argv[0] in an editable command, even if the old binary is missing.
/// An empty field represents the full default command, including its arguments.
pub fn with_executable(command: &str, default: &str, file: &Path) -> Result<String> {
    ensure!(file.is_absolute(), tr("请选择可执行文件的绝对路径"));
    let path = file.to_str().context(tr("无法将此路径保存为 UTF-8 命令"))?;
    ensure!(!path.contains(['\n', '\r']), tr("程序路径不能包含换行"));
    let line = if command.trim().is_empty() {
        default
    } else {
        command
    };
    let mut words = HOST
        .split(line)
        .context(tr("命令中的引号不匹配，请先修正参数"))?;
    if let Some(first) = words.first_mut()
        && !first.starts_with('-')
    {
        *first = path.to_owned();
    } else {
        // Allow a draft containing just flags before choosing the binary.
        words.insert(0, path.to_owned());
    }
    Ok(shell_words::join(words))
}

pub fn program(command: &str, go: &GoPaths) -> Result<(PathBuf, Vec<String>)> {
    program_in("", command, go, &BTreeMap::new(), None)
}

fn npm_language(lang: &str) -> bool {
    matches!(lang, "php" | "python" | "typescript" | "javascript" | "vue")
}

/// Validate the editable launcher without requiring all SDKs to be installed
/// yet. Settings can save the command before a missing runtime is repaired.
pub fn program_in(
    lang: &str,
    command: &str,
    go: &GoPaths,
    roots: &BTreeMap<String, PathBuf>,
    project: Option<&Path>,
) -> Result<(PathBuf, Vec<String>)> {
    let (file, args) = command_words(command)?;
    let bin = server_file(&file, go, || {
        if npm_language(lang) {
            sdk::Kind::Node.detect(roots)?.tool()
        } else {
            None
        }
    })?;
    ensure!(
        toolchain::outside(&bin, project),
        tr("请使用项目目录外的语言服务器")
    );
    HOST.npm_script(&bin, project)?;
    Ok((bin, args))
}

fn server_file(
    file: &str,
    go: &GoPaths,
    node: impl FnOnce() -> Option<PathBuf>,
) -> Result<PathBuf> {
    HOST.find(file, go, true).or_else(|err| {
        // npm installed under a version manager may not be on the app's PATH.
        if Path::new(file).file_name() == Some(file.as_ref())
            && let Some(node) = node()
            && let Some(candidate) = HOST.candidate(&node.with_file_name(file), true)
        {
            return Ok(candidate);
        }
        Err(err)
    })
}

fn command_words(command: &str) -> Result<(String, Vec<String>)> {
    let mut words = HOST.split(command)?.into_iter();
    let file = words
        .next()
        .filter(|s| !s.is_empty())
        .context(tr("请输入语言服务器程序路径"))?;
    Ok((file, words.collect()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Starting,
    Ready,
    Querying,
    Matched,
    Empty,
    MissingPackage,
    FileLimit(u32),
    Failed,
    Unavailable(&'static str),
    Idle,
}

#[derive(Debug)]
pub struct Report {
    pub phase: Phase,
    pub language: String,
    pub detail: String,
}

pub struct Client {
    pub(super) defer_java_types: bool,
    config: config::LanguageConfig,
    languages: Option<BTreeSet<String>>,
    commands: BTreeMap<String, String>,
    timeout: Duration,
    limit_mib: u64,
    file_mib: u32,
    session: Mutex<Option<Session>>,
    // A successful initialize doesn't mean the project index is ready.
    released: AtomicBool,
    status: Mutex<Arc<Report>>,
}
impl Client {
    pub fn new(commands: BTreeMap<String, String>, seconds: u32) -> Self {
        Self {
            defer_java_types: false,
            config: Default::default(),
            languages: None,
            commands,
            limit_mib: memory::LIMIT_MIB,
            file_mib: 8,
            timeout: Duration::from_secs(seconds.clamp(2, 60).into()),
            session: Default::default(),
            released: AtomicBool::new(false),
            status: Mutex::new(Arc::new(Report {
                phase: Phase::Waiting,
                language: String::new(),
                detail: tr("等待首次导航").into(),
            })),
        }
    }
    pub fn with_file_limit(mut self, mib: u32) -> Self {
        self.file_mib = mib.clamp(1, 16);
        self.session = Default::default();
        self
    }
    pub fn file_limit_bytes(&self) -> usize {
        file_bytes(self.file_mib)
    }
    fn report_file_limit(&self, language: &str) -> Arc<Report> {
        self.update(
            Phase::FileLimit(self.file_mib),
            language,
            tf!(
                "源码超过 LSP 单文件上限 {} MiB，可在「语言与工具链 → 高级设置」中调整",
                "Source exceeds LSP limit of {} MiB. Adjust in Languages & Tools → Advanced",
                self.file_mib
            ),
        )
    }
    pub fn with_memory_limit(mut self, mib: u32) -> Self {
        self.limit_mib = u64::from(mib.clamp(MIN_MIB, MAX_MIB));
        self.session = Default::default();
        self
    }
    pub fn memory_limit_mib(&self) -> u64 {
        self.limit_mib
    }
    pub fn with_config(mut self, config: config::LanguageConfig) -> Self {
        self.config = config;
        self.session = Default::default();
        self
    }
    pub fn config(&self) -> &config::LanguageConfig {
        &self.config
    }
    pub fn with_languages(mut self, languages: Option<BTreeSet<String>>) -> Self {
        self.languages = languages;
        self.session = Default::default();
        self
    }
    pub fn language_for(&self, path: &Path) -> &str {
        self.config
            .language_for(path)
            .unwrap_or_else(|| match LanguageId::detect(path) {
                LanguageId::Tsx => "typescript",
                other => other.editor(),
            })
    }
    pub fn enabled_for(&self, path: &Path) -> bool {
        self.languages
            .as_ref()
            .is_none_or(|ids| ids.contains(self.language_for(path)))
    }
    /// During a Go restart the local index can answer verified queries before
    /// initialize finishes. Custom servers retain ownership of their files.
    pub fn resuming_go(&self, id: &SourceId) -> bool {
        self.released.load(std::sync::atomic::Ordering::Relaxed)
            && id.git_path().is_some()
            && LanguageId::detect(id.path()) == LanguageId::Go
            && self.config.matching(id.path()).is_none()
            && self.enabled_for(id.path())
    }
    pub fn status(&self) -> String {
        self.report().detail.clone()
    }
    fn update(&self, phase: Phase, language: &str, detail: String) -> Arc<Report> {
        let report = Arc::new(Report {
            phase,
            language: language.into(),
            detail,
        });
        *self.status.lock().unwrap() = report.clone();
        report
    }
    pub fn report(&self) -> Arc<Report> {
        self.status.lock().unwrap().clone()
    }
    // Offline resolution can identify a missing import after the server has
    // answered. A later query may already own the shared status by then.
    pub(super) fn missing_package(&self, report: &mut Arc<Report>, package: &str) {
        let missing = Arc::new(Report {
            phase: Phase::MissingPackage,
            language: report.language.clone(),
            detail: tf!(
                "项目依赖未安装 · {package}",
                "Missing project dependency · {package}"
            ),
        });
        let mut current = self.status.lock().unwrap();
        if Arc::ptr_eq(&current, report) {
            *current = missing.clone();
        }
        *report = missing;
    }
    /// Never block the UI behind a running request. Reap the child off-thread.
    pub fn release_idle(&self, idle: Duration) -> bool {
        let Ok(mut session) = self.session.try_lock() else {
            return false;
        };
        let Some(s) = session.as_ref() else {
            return false;
        };
        if s.memory.exceeded() {
            self.update(Phase::Failed, &s.key.language, s.memory.message());
        } else if s.last_used.elapsed() >= idle {
            self.update(Phase::Idle, "", tr("空闲已释放，下次导航自动启动").into());
        } else {
            return false;
        }
        self.released
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let expired = session.take();
        std::thread::spawn(move || drop(expired));
        true
    }
    /// Sampled group peak, including helpers started in the private group.
    pub fn peak_bytes(&self) -> Option<u64> {
        self.session
            .try_lock()
            .ok()?
            .as_ref()
            .map(|s| s.memory.observe(&s.child))
    }
    pub fn process_id(&self) -> Option<u32> {
        self.session.try_lock().ok()?.as_ref().map(|s| s.child.id())
    }
    fn prepare(
        &self,
        id: &SourceId,
        go: &GoPaths,
        sdk: Option<&sdk::Installation>,
        roots: &BTreeMap<String, PathBuf>,
    ) -> Option<(Key, String, Result<Command>)> {
        let lang = self.language_for(id.path());
        let custom = self.config.matching(id.path());
        let root = id.project_root();
        let mut key = Key {
            root: root.to_owned(),
            ..Default::default()
        };
        let (label, prepared) = if let Some(entry) = custom {
            key.language = entry.id.clone();
            key.custom = true;
            let command = entry.prepare(root).map(|(command, sdk)| {
                key.custom_sdk = sdk;
                command
            });
            (entry.id.as_str(), command)
        } else {
            let (_, label, default) = SERVERS.iter().find(|(key, _, _)| *key == lang)?;
            let default = default_command(default, self.limit_mib as u32);
            let command = self
                .commands
                .get(lang)
                .map(String::as_str)
                .unwrap_or(&default);
            key.language = lang.to_owned();
            if lang == "go" && id.git_path().is_some() {
                key.workspace = Some(modules::go_workspace(id).0);
            }
            key.go_paths = go.paths.clone();
            // Local virtual environments are source roots, never launch paths.
            key.sdk = sdk.cloned().filter(|sdk| !sdk.root.starts_with(root));
            let command = inspect(lang, command, go, roots, Some(root)).map(|launch| {
                let mut command = launch.command();
                key.runtime = launch.runtime;
                command.current_dir(root);
                command
            });
            (*label, command)
        };
        let label = prepared
            .as_ref()
            .ok()
            .and_then(|cmd| Path::new(cmd.get_program()).file_name()?.to_str())
            .map_or_else(
                || label.to_owned(),
                |program| format!("{label} · {program}"),
            );
        Some((key, label, prepared))
    }

    /// Run on a background thread after opening a trusted project source.
    /// A click always wins over speculative work. Never start a second session.
    pub fn preload(
        &self,
        id: &SourceId,
        go_overrides: [Option<PathBuf>; 3],
        roots: &BTreeMap<String, PathBuf>,
    ) {
        if id.git_path().is_none()
            || self.config.matching(id.path()).is_some()
            || !self.enabled_for(id.path())
            || LanguageId::detect(id.path()) == LanguageId::Vue
        {
            return;
        }
        let lang = LanguageId::detect(id.path());
        let go = if lang == LanguageId::Go {
            GoPaths::detect(Some(id), go_overrides)
        } else {
            GoPaths::default()
        };
        let sdk = sdk::Kind::for_language(lang)
            .and_then(|kind| kind.for_project(roots, Some(id.project_root())));
        let Some((key, label, prepared)) = self.prepare(id, &go, sdk.as_ref(), roots) else {
            return;
        };
        let Ok(mut session) = self.session.try_lock() else {
            return;
        };
        if session.as_ref().is_some_and(|s| s.key == key) {
            return;
        }
        let language = key.language.clone();
        // gopls loads workspace metadata on initialized. Holding an open file
        // during idle time additionally triggers deep analysis of its imports.
        let text = if lang == LanguageId::Go {
            None
        } else {
            match id.read(self.file_limit_bytes()) {
                Ok(text) => Some(text),
                Err(e) => {
                    if e.is::<crate::FileTooLarge>() {
                        self.report_file_limit(&language);
                    }
                    return;
                }
            }
        };
        let result = (|| -> Result<()> {
            let command = prepared?;
            *session = None;
            self.update(
                Phase::Starting,
                &language,
                tf!("正在预加载 {label}", "Preloading {label}"),
            );
            let mut service = Session::start(
                key,
                command,
                Instant::now() + self.timeout,
                &AtomicBool::new(false),
                self.limit_mib,
            )?;
            if let Some(text) = text {
                service.open_document(id, &text, lang)?;
            }
            *session = Some(service);
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.update(
                    Phase::Ready,
                    &language,
                    tf!(
                        "{label} 已启动，索引在后台加载",
                        "{label} started. Index loading in background"
                    ),
                );
            }
            Err(e) => {
                self.update(failure_phase(&e), &language, format!("{label} · {e}"));
            }
        }
    }

    pub(super) fn navigate(
        &self,
        search: &mut Search<'_>,
        report: &mut Option<Arc<Report>>,
        roots: &BTreeMap<String, PathBuf>,
        script: Option<&crate::vue::ScriptDocument>,
    ) -> Option<Vec<Target>> {
        let id = search.q.source;
        let composer = search.lang == LanguageId::Php
            && matches!(id.origin(), Origin::Dependency {version, ..} if version=="vendor");
        if id.virtual_uri().is_none()
            && search.lang != LanguageId::Go
            && !composer
            && !ecma::npm::is_dependency(id)
        {
            id.git_path()?;
        }
        let custom = self.config.matching(id.path());
        let (mut key, label, prepared) =
            self.prepare(id, &search.go_paths, search.sdk.as_ref(), roots)?;
        let language = key.language.clone();
        if search.q.text.len() > self.file_limit_bytes()
            || script.is_some_and(|doc| doc.text.len() > self.file_limit_bytes())
        {
            *report = Some(self.report_file_limit(&language));
            return None;
        }
        let end = Instant::now() + self.timeout;
        let mut session = self.session.lock().ok()?;
        if search.q.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let result = (|| -> Result<(Vec<Target>, bool)> {
            let command = prepared?;
            if Instant::now() >= end {
                return Err(RequestFailure::TimedOut.into());
            }
            if language == "go"
                && !key.custom
                && id.git_path().is_none()
                && let Some(previous) = session.as_ref().filter(|s| s.key.root == key.root)
            {
                key.workspace.clone_from(&previous.key.workspace);
            }
            if session
                .as_ref()
                .is_none_or(|s| s.key != key || s.memory.exceeded())
            {
                *session = None;
                self.update(
                    Phase::Starting,
                    &language,
                    tf!("正在启动 {label} 服务", "Starting {label} service"),
                );
                *session = Some(Session::start(
                    key,
                    command,
                    end,
                    search.q.cancel,
                    self.limit_mib,
                )?);
            }
            let s = session.as_mut().unwrap();
            self.update(
                Phase::Querying,
                &language,
                tf!(
                    "{label} · 正在查询 {}",
                    "{label} · Looking up {}",
                    search.name
                ),
            );
            let response = s.query(search, custom, end, script)?;
            self.released
                .store(false, std::sync::atomic::Ordering::Relaxed);
            s.last_used = Instant::now();
            Ok(response)
        })();

        let fallback = if search.local.is_empty() {
            ""
        } else {
            tr("，已使用内置导航")
        };
        match result {
            Ok((hits, _)) if !hits.is_empty() || !search.deferred.is_empty() => {
                let count = hits.len() + search.deferred.len();
                search.truncated |= search.oversized_target;
                *report = Some(self.update(
                    Phase::Matched,
                    &language,
                    tf!(
                        "{label} · 上次导航匹配 {count} 处 · {}",
                        "{label} · Last matches: {count} · {}",
                        search.name
                    ),
                ));
                Some(hits)
            }
            Ok(_) if search.oversized_target => {
                *report = Some(self.report_file_limit(&language));
                None
            }
            Ok((_, returned_locations)) => {
                let reason = if returned_locations
                    && search.lang == LanguageId::Go
                    && matches!(
                        search.q.intent,
                        Intent::Implementations | Intent::Interfaces
                    ) {
                    tr("服务未返回符合跳转方向的有效声明")
                } else if returned_locations {
                    tr("服务返回了位置，但无法验证目标文件或行列")
                } else {
                    tr("服务未返回位置")
                };
                *report = Some(self.update(
                    Phase::Empty,
                    &language,
                    format!("{label} · {} · {reason}{fallback}", search.name),
                ));
                None
            }
            Err(e) => {
                search.deferred.clear();
                if search.q.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    let phase = if let Some(s) = session.as_mut() {
                        s.last_used = Instant::now();
                        Phase::Ready
                    } else {
                        Phase::Waiting
                    };
                    self.update(phase, &language, tr("已取消查询").into());
                    return None;
                }
                // A JSON-RPC error is a reply from a live server. Also let a
                // cold workspace finish loading after one missed deadline.
                // Never keep a repeatedly unresponsive transport.
                let keep = session.as_mut().is_some_and(|s| {
                    let reusable = match e.downcast_ref::<RequestFailure>() {
                        Some(RequestFailure::Rejected(_) | RequestFailure::Cancelled) => true,
                        Some(RequestFailure::TimedOut) => {
                            !std::mem::replace(&mut s.timed_out, true)
                        }
                        None => false,
                    };
                    if reusable {
                        s.last_used = Instant::now();
                    }
                    reusable
                });
                if !keep {
                    *session = None;
                }
                let sdk = if language == "go" {
                    search.go_paths.paths[0]
                        .as_ref()
                        .map(|root| format!(" · GOROOT {}", root.display()))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let phase = failure_phase(&e);
                *report =
                    Some(self.update(phase, &language, format!("{label} · {e}{sdk}{fallback}")));
                None
            }
        }
    }
}

fn failure_phase(e: &anyhow::Error) -> Phase {
    e.downcast_ref::<dependencies::Unavailable>()
        .map_or(Phase::Failed, |issue| Phase::Unavailable(issue.caption))
}

fn document_position(before: &str) -> Value {
    json!({"line":before.bytes().filter(|c|*c==b'\n').count(),"character":before.rsplit('\n').next().unwrap_or("").encode_utf16().count()})
}

fn byte_column(line: &str, utf16: usize) -> Option<usize> {
    let mut n = 0;
    for (i, c) in line.char_indices() {
        if n == utf16 {
            return Some(i);
        }
        n += c.len_utf16();
        if n > utf16 {
            return None;
        }
    }
    (n == utf16).then_some(line.len())
}
// A server can reject either of the two navigation methods. Transport,
// cancellation and timeout errors still abort the shared request.
fn optional_reply(result: Result<Value>) -> Result<Option<Value>> {
    match result {
        Err(e)
            if matches!(
                e.downcast_ref::<RequestFailure>(),
                Some(RequestFailure::Rejected(_))
            ) =>
        {
            Ok(None)
        }
        other => other.map(Some),
    }
}

fn server_path(url: &Url) -> Option<PathBuf> {
    let file = url.to_file_path().ok()?;
    #[cfg(windows)]
    let file = windows_url_path(file.to_str()?)?;
    Some(file)
}

// The URL crate returns ordinary drive/UNC paths. SourceId and SDK roots
// use canonical Windows prefixes. Restore just that prefix, without touching
// any untrusted server path before the existing root and source checks.
#[cfg(any(windows, test))]
fn windows_url_path(path: &str) -> Option<PathBuf> {
    let (prefix, tail) = if let Some(unc) = path.strip_prefix(r"\\") {
        unc.split_once('\\')?;
        (r"\\?\UNC\".to_owned(), unc)
    } else {
        let drive = path.chars().next()?.to_ascii_uppercase();
        if !drive.is_ascii_alphabetic() {
            return None;
        }
        (format!(r"\\?\{drive}:\"), path[1..].strip_prefix(r":\")?)
    };
    if tail.contains(['\0', '/', ':', '?'])
        || tail
            .split('\\')
            .any(|s| s.is_empty() || s.ends_with(['.', ' ']))
    {
        return None;
    }
    Some(PathBuf::from(prefix + tail))
}

fn locations(
    search: &mut Search<'_>,
    result: Value,
    custom: Option<&config::Language>,
    session: &mut Session,
    end: Instant,
) -> Result<Vec<Target>> {
    let list = match result {
        Value::Array(list) => list,
        v => vec![v],
    };
    let mut out = vec![];
    let modules = (search.lang == LanguageId::Go).then(|| modules::Modules::read(search.q.source));
    let mut remaining = virtual_documents::FETCH_LIMIT;
    for item in list {
        check_cancel(search.q.cancel)?;
        if out.len() == LIMIT {
            search.truncated = true;
            break;
        }
        let Some(raw) = item["uri"].as_str().or_else(|| item["targetUri"].as_str()) else {
            continue;
        };
        if search.lang == LanguageId::Vue
            && custom.is_none()
            && session.opened.as_ref().is_some_and(|(uri, _)| uri == raw)
        {
            continue;
        }
        let Ok(url) = Url::parse(raw) else { continue };
        let source = if url.scheme() != "file" {
            let Some(id) = session.virtual_target(search, raw, custom, end, &mut remaining)? else {
                continue;
            };
            id
        } else {
            let Some(file) = server_path(&url) else {
                continue;
            };
            let custom_sdk = custom.zip(session.key.custom_sdk.as_deref());
            // SDK sources are read-only even if installed under a project.
            if let Some((language, root)) = custom_sdk
                && file.starts_with(root)
                && !file.starts_with(search.q.source.project_root())
            {
                let Some(id) = language.source(root, search.q.source, &file) else {
                    continue;
                };
                id
            } else if !session.key.custom
                && let Some(id) = modules
                    .as_ref()
                    .and_then(|m| m.server_dependency(search.q.source, &file, &search.go_paths))
            {
                id
            } else if let Some(id) = search
                .sdk
                .as_ref()
                .and_then(|s| s.source(search.q.source, &file))
            {
                // The built-in Vue server received a JS/TS script projection.
                // Keep the SDK boundary and the original language for raw SFCs.
                let lang = if search.lang == LanguageId::Vue && !session.key.custom {
                    LanguageId::JavaScript
                } else {
                    search.lang
                };
                if !lang.compatible(LanguageId::detect(id.path())) {
                    continue;
                }
                id
            } else {
                let Ok(relative) = file.strip_prefix(search.q.source.project_root()) else {
                    continue;
                };
                if !source::safe(relative)
                    || modules
                        .as_ref()
                        .is_some_and(|m| m.local_dependency(relative))
                {
                    continue;
                }
                if relative.iter().any(|c| c == "node_modules")
                    && ecma::module_path(search.q.source.path())
                {
                    let Some(dep) = ecma::npm::target(search.q.source, relative) else {
                        continue;
                    };
                    dep
                } else if relative.components().any(|c| c.as_os_str() == "vendor") {
                    if search.lang != LanguageId::Php || session.key.custom {
                        continue;
                    }
                    let Some(dep) = php::composer_target(search.q.source, relative) else {
                        continue;
                    };
                    dep
                } else {
                    search.q.source.at(Origin::Project, relative)?
                }
            }
        };
        let range = if item["targetSelectionRange"].is_object() {
            &item["targetSelectionRange"]
        } else {
            &item["range"]
        };
        let start = &range["start"];
        let (Some(row), Some(col)) = (start["line"].as_u64(), start["character"].as_u64()) else {
            continue;
        };
        let java_annotation = search.java_annotation && custom.is_none();
        let java = (java_annotation || source.virtual_uri().is_some())
            && search.lang == LanguageId::Java
            && search.q.intent == Intent::Declaration;
        let php_definition = search.lang == LanguageId::Php
            && matches!(
                search.q.intent,
                Intent::Declaration | Intent::Implementations
            );
        let name = search.name.clone();
        let cancel = search.q.cancel;
        // Validated server paths can point to generated sources larger than
        // the index scan limit. Retain the total per-query budget.
        let Some(doc) = search.load_bounded(&source, Some(search.lsp_bytes))? else {
            continue;
        };
        let row = row as usize;
        let mut pos = doc.lines.get(row).and_then(|offset| {
            let line = doc.text[*offset..].split('\n').next()?;
            Some(Position {
                row,
                byte: byte_column(line, col as usize)?,
            })
        });
        // A Location can span the entire PHP method, starting at its docblock.
        // Resolve only a matching definition inside that range.
        if php_definition
            && doc.text.len() <= crate::syntax::MAX_SOURCE_BYTES
            && let Some(first) = pos
            && let Some(last) = range["end"]["line"].as_u64()
            && let Some(offset) = first.offset(&doc.text)
            && !doc.text[offset..].starts_with(&name)
            && let Some(symbol) = crate::document_symbols(source.path(), &doc.text, cancel)?
                .into_iter()
                .find(|s| {
                    s.kind == SymbolKind::Definition
                        && s.name == name
                        && s.line > row
                        && (s.line - 1) as u64 <= last
                })
        {
            pos = Some(Position {
                row: symbol.line - 1,
                byte: symbol.column - 1,
            });
        }
        if java
            && doc.text.len() <= crate::syntax::MAX_SOURCE_BYTES
            && (java_annotation
                || !pos
                    .and_then(|p| p.offset(&doc.text))
                    .is_some_and(|i| doc.text[i..].starts_with(&name)))
        {
            pos = virtual_documents::java_position(
                &source,
                doc,
                &name,
                pos,
                java_annotation,
                cancel,
            )?;
        }
        if let Some(t) = pos.and_then(|p| doc.target(source, p, Evidence::LanguageServer)) {
            out.push(t);
        }
    }
    Ok(out)
}

#[derive(Default, PartialEq)]
struct Key {
    root: PathBuf,
    workspace: Option<PathBuf>,
    runtime: Option<sdk::Installation>,
    language: String,
    go_paths: [Option<PathBuf>; 3],
    sdk: Option<sdk::Installation>,
    custom: bool,
    custom_sdk: Option<PathBuf>,
}
#[derive(Debug)]
enum RequestFailure {
    TimedOut,
    Cancelled,
    Rejected(String),
}
impl std::fmt::Display for RequestFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TimedOut => tr("请求超时"),
            Self::Cancelled => tr("请求已取消"),
            Self::Rejected(message) => message,
        })
    }
}
impl std::error::Error for RequestFailure {}

#[derive(PartialEq)]
enum Indexing {
    Unknown,
    Running,
    Finished,
}

struct Session {
    key: Key,
    child: Arc<ProcessGroup>,
    memory: memory::Watch,
    indexing: Indexing,
    capabilities: editing::Capabilities,
    editing: Option<editing::Document>,
    opened: Option<(String, Revision)>,
    tx: mpsc::SyncSender<Value>,
    rx: mpsc::Receiver<Value>,
    serial: u64,
    documents: virtual_documents::Cache,
    last_used: Instant,
    timed_out: bool,
    source_definition: bool,
}
fn read_packet(reader: &mut impl BufRead) -> Result<Value> {
    let mut length = None;
    let mut header = String::new();
    loop {
        let previous = header.len();
        ensure!(
            reader.by_ref().take(8192).read_line(&mut header)? > 0 && header.len() <= 8192,
            tr("无效的 LSP 消息头")
        );
        let line = header[previous..].trim();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("Content-Length")
        {
            length = Some(v.trim().parse::<usize>()?);
        }
    }
    let len = length.context(tr("缺少消息长度"))?;
    ensure!(len <= 16 * 1024 * 1024, tr("LSP 响应过大"));
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
fn uri(path: &Path) -> Result<String> {
    Ok(Url::from_file_path(path)
        .map_err(|_| anyhow::anyhow!(tr("无效的源码路径")))?
        .to_string())
}

fn server_response(packet: &Value, method: &str, python: Option<&Path>) -> Value {
    match method {
        "workspace/configuration" => Value::Array(
            packet["params"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| match (item["section"].as_str(), python) {
                    (Some("python"), Some(path)) => json!({"pythonPath":path}),
                    (Some("python.pythonPath"), Some(path)) => json!(path),
                    _ => Value::Null,
                })
                .collect(),
        ),
        "workspace/applyEdit" => json!({"applied":false}),
        _ => Value::Null,
    }
}

impl Session {
    fn start(
        key: Key,
        mut command: Command,
        end: Instant,
        cancel: &AtomicBool,
        limit_mib: u64,
    ) -> Result<Self> {
        let root = uri(key.workspace.as_ref().unwrap_or(&key.root))?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if !key.custom && key.language == "go" {
            for (k, path) in ["GOROOT", "GOPATH", "GOMODCACHE"]
                .into_iter()
                .zip(&key.go_paths)
            {
                if let Some(path) = path {
                    command.env(k, path);
                }
            }
            if let Some(dir) = &key.go_paths[0] {
                let bin = dir.join("bin");
                let env = std::env::var_os("PATH").unwrap_or_default();
                command.env(
                    "PATH",
                    std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&env)))?,
                );
            }
            command
                .env("GOPROXY", "off")
                .env("GOTOOLCHAIN", "local")
                .env("GOMEMLIMIT", format!("{}MiB", limit_mib * 3 / 4))
                .env("GOMAXPROCS", "4");
        }
        if let Some(sdk) = &key.sdk {
            ensure!(
                !sdk.root.starts_with(&key.root),
                tr("不自动执行项目目录中的 SDK")
            );
            sdk.configure(&mut command)?;
        }
        // The launcher's interpreter need not match the project language.
        if let Some(runtime) = &key.runtime
            && key.sdk.as_ref() != Some(runtime)
        {
            runtime.configure(&mut command)?;
        }
        if !key.custom
            && matches!(
                key.language.as_str(),
                "php" | "python" | "typescript" | "javascript" | "vue"
            )
        {
            let mut options = std::env::var_os("NODE_OPTIONS").unwrap_or_default();
            options.push(format!(" --max-old-space-size={}", limit_mib / 2));
            command.env("NODE_OPTIONS", options);
        }
        let mut child = ProcessGroup::spawn(command).map_err(|e| {
            anyhow::anyhow!(tf!("语言服务器启动失败，{e}。请检查可执行文件和启动脚本的解释器路径", "Language server failed to start: {e}. Check the executable and script interpreter paths"))
        })?;
        let mut input = child.take_stdin().unwrap();
        let mut output = BufReader::new(child.take_stdout().unwrap());
        let child = Arc::new(child);
        let memory = memory::Watch::start(child.clone(), limit_mib);
        let (tx, write) = mpsc::sync_channel::<Value>(16);
        let (send, rx) = mpsc::sync_channel(16);
        std::thread::spawn(move || {
            for v in write {
                let bytes = v.to_string();
                if write!(input, "Content-Length: {}\r\n\r\n{}", bytes.len(), bytes)
                    .and_then(|_| input.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        // Servers may ask for configuration between queries, including while
        // indexing after returning an initial empty result.
        let python = key
            .sdk
            .as_ref()
            .filter(|s| s.kind == sdk::Kind::Python)
            .and_then(|s| s.tool());
        let replies = tx.clone();
        std::thread::spawn(move || {
            while let Ok(packet) = read_packet(&mut output) {
                if let (Some(id), Some(method)) = (packet.get("id"), packet["method"].as_str()) {
                    let reply = server_response(&packet, method, python.as_deref());
                    if replies
                        .try_send(json!({"jsonrpc":"2.0","id":id,"result":reply}))
                        .is_err()
                    {
                        break;
                    }
                } else if (packet.get("id").is_some()
                    || matches!(
                        packet["method"].as_str(),
                        Some("indexingStarted" | "indexingEnded" | "experimental/serverStatus")
                    ))
                    && send.send(packet).is_err()
                {
                    break;
                }
            }
        });
        let mut s = Self {
            key,
            child,
            memory,
            indexing: Indexing::Unknown,
            capabilities: Default::default(),
            editing: None,
            opened: None,
            tx,
            rx,
            serial: 0,
            documents: Default::default(),
            last_used: Instant::now(),
            timed_out: false,
            source_definition: false,
        };
        let mut params = json!({
            "processId":std::process::id(),
            "rootUri":root,
            "workspaceFolders":[{"uri":root,"name":"Alula"}],
            "capabilities":{
                "general":{"positionEncodings":["utf-16"]},
                "workspace":{"configuration":true},
                "textDocument":{"definition":{"linkSupport":true},
                "synchronization":{"didSave":true},
                "completion":{"contextSupport":true,"completionItem":{"snippetSupport":true}},
                "signatureHelp":{"contextSupport":true,"signatureInformation":{"parameterInformation":{"labelOffsetSupport":true}}},
                "formatting":{}}
            }
        });
        // A one-shot definition request must wait for the semantic TS server.
        // Its syntax-only companion returns the local import while indexing.
        if matches!(s.key.language.as_str(), "typescript" | "javascript")
            || (s.key.language == "vue" && !s.key.custom)
        {
            params["initializationOptions"] = json!({"tsserver":{"useSyntaxServer":"never"}});
        }
        if !s.key.custom && s.key.language == "go" {
            params["initializationOptions"] =
                json!({"diagnosticsTrigger":"Save","diagnosticsDelay":"3m","staticcheck":false});
        }
        if !s.key.custom && s.key.language == "rust" {
            params["capabilities"]["experimental"] = json!({"serverStatusNotification": true});
            params["initializationOptions"] =
                json!({"cachePriming":{"enable":false},"lru":{"capacity":48},"numThreads":2});
        }
        if s.key.language == "java" {
            params["initializationOptions"] =
                json!({"extendedClientCapabilities":{"classFileContentsSupport":true}});
        }
        let init = s.call("initialize", params, end, cancel)?;
        s.capabilities = editing::Capabilities::parse(&init["capabilities"]);
        s.source_definition = node::supports_source_definition(&init);
        ensure!(
            init["capabilities"]["positionEncoding"]
                .as_str()
                .unwrap_or("utf-16")
                == "utf-16",
            tr("不支持的位置编码")
        );
        s.send(json!({"method":"initialized","params":{}}))?;
        Ok(s)
    }
    fn send(&self, mut packet: Value) -> Result<()> {
        ensure!(!self.memory.exceeded(), self.memory.message());
        packet["jsonrpc"] = json!("2.0");
        self.tx
            .try_send(packet)
            .map_err(|_| anyhow::anyhow!(tr("服务未响应")))
    }
    fn receive(&mut self, timeout: Duration) -> Result<Option<Value>> {
        let packet = match self.rx.recv_timeout(timeout) {
            Ok(packet) => packet,
            Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
            Err(_) if self.memory.exceeded() => bail!(self.memory.message()),
            Err(_) if self.serial == 1 => {
                bail!(tr(
                    "服务在初始化时退出，请检查「语言与工具链」中的启动参数及本机运行环境"
                ))
            }
            Err(_) => bail!(tr("服务已退出")),
        };
        match packet["method"].as_str() {
            Some("indexingStarted") => self.indexing = Indexing::Running,
            Some("indexingEnded") => self.indexing = Indexing::Finished,
            Some("experimental/serverStatus") if self.key.language == "rust" => {
                if let Some(ready) = packet["params"]["quiescent"].as_bool() {
                    self.indexing = if ready {
                        Indexing::Finished
                    } else {
                        Indexing::Running
                    };
                }
            }
            _ => return Ok(Some(packet)),
        }
        Ok(None)
    }
    fn call(
        &mut self,
        method: &str,
        params: Value,
        end: Instant,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        let mut retried = false;
        self.serial += 1;
        self.send(json!({"id":self.serial,"method":method,"params":params}))?;
        loop {
            let cancelled = cancel.load(std::sync::atomic::Ordering::Relaxed);
            if cancelled || Instant::now() >= end {
                self.send(json!({"method":"$/cancelRequest","params":{"id":self.serial}}))?;
                return Err(if cancelled {
                    RequestFailure::Cancelled
                } else {
                    RequestFailure::TimedOut
                }
                .into());
            }
            if let Some(mut packet) =
                self.receive(Duration::from_millis(if self.editing.is_some() {
                    10
                } else {
                    50
                }))?
                && packet["id"].as_u64() == Some(self.serial)
            {
                self.timed_out = false;
                // rust-analyzer invalidates requests when its initial crate
                // graph arrives, even though the opened text has not changed.
                if method.starts_with("textDocument/") && packet["error"]["code"] == -32801 {
                    // gopls may invalidate a warm request when the workspace
                    // snapshot changes. Reissue once under the same deadline.
                    if self.key.language == "go" && !retried && !self.key.custom {
                        retried = true;
                        self.serial += 1;
                        self.send(json!({"id":self.serial,"method":method,"params":params}))?;
                        continue;
                    }
                    return Ok(Value::Null);
                }
                if !packet["error"].is_null() {
                    let message = packet["error"]["message"]
                        .as_str()
                        .unwrap_or(tr("服务返回错误"))
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(180)
                        .collect();
                    return Err(RequestFailure::Rejected(message).into());
                }
                return Ok(packet["result"].take());
            }
        }
    }
    fn open_document(&mut self, source: &SourceId, text: &str, lang: LanguageId) -> Result<String> {
        let uri = uri(&source.root().join(source.path()))?;
        let revision = Revision::of(text);
        if self
            .opened
            .as_ref()
            .is_some_and(|(old, rev)| old == &uri && *rev == revision)
        {
            return Ok(uri);
        }
        self.close_document()?;
        let language = match lang {
            _ if self.key.custom => self.key.language.as_str(),
            LanguageId::Tsx => "typescriptreact",
            LanguageId::JavaScript if source.path().extension().is_some_and(|x| x == "jsx") => {
                "javascriptreact"
            }
            v => v.editor(),
        };
        self.send(json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":language,"version":self.serial,"text":text}}}))?;
        self.opened = Some((uri.clone(), revision));
        Ok(uri)
    }
    fn close_document(&mut self) -> Result<()> {
        self.editing = None;
        if let Some((uri, _)) = self.opened.take() {
            self.send(
                json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}),
            )?;
        }
        Ok(())
    }
    fn query(
        &mut self,
        search: &mut Search<'_>,
        custom: Option<&config::Language>,
        end: Instant,
        script: Option<&crate::vue::ScriptDocument>,
    ) -> Result<(Vec<Target>, bool)> {
        let q = &search.q;
        let (uri, before) = match (script, q.source.virtual_uri()) {
            (Some(script), _) => (
                self.open_script(q.source, script)?,
                &script.text[..script.offset],
            ),
            (_, Some(value)) => (value.to_owned(), &q.text[..search.start]),
            _ => (
                self.open_document(q.source, q.text, search.lang)?,
                &q.text[..search.start],
            ),
        };
        let pos = document_position(before);
        let mut params = json!({"textDocument":{"uri":uri},"position":pos});
        let method = match q.intent {
            Intent::References => {
                params["context"] = json!({"includeDeclaration":false});
                "textDocument/references"
            }
            Intent::Implementations | Intent::Interfaces => "textDocument/implementation",
            _ => "textDocument/definition",
        };
        let cancel = q.cancel;
        // A definition probe must not consume the initial retry window for
        // an interface's implementation request.
        let cold = self.serial == 1 && !self.key.custom;
        let result = (|| {
            if script.is_some()
                || (!self.key.custom
                    && search.lang.compatible(LanguageId::JavaScript)
                    && search.q.intent == Intent::Declaration)
            {
                return self.script_targets(search, params, end);
            }
            // Probe once in the same document and deadline. A server may
            // have no implementation provider or only understand contracts.
            // Go type references also occur without call punctuation, e.g.
            // []pkg.Item, map[K]*pkg.Item and type arguments.
            if !self.key.custom
                && (implementations::call(search)
                    || (search.lang == LanguageId::Go
                        && search.q.intent == Intent::Implementations))
            {
                let definition = self.query_ready(
                    "textDocument/definition",
                    params.clone(),
                    end,
                    cancel,
                    cold && search.lang != LanguageId::Go,
                );
                if let Some(def) = optional_reply(definition)?
                    && (def.is_object() || def.as_array().is_some_and(|a| a.len() == 1))
                {
                    let flags = (search.truncated, search.oversized_target);
                    let hits = locations(search, def, custom, self, end)?;
                    if let [target] = hits.as_slice()
                        && let Some(body) = implementations::body(search, target)
                    {
                        // Preserve overrides without retrying an empty reply
                        // when a verified concrete destination already exists.
                        if body == implementations::Body::Overridable
                            && let Some(reply) =
                                optional_reply(self.call(method, params, end, cancel))?
                        {
                            let overrides = locations(search, reply, custom, self, end)?;
                            if !overrides.is_empty() {
                                return Ok((overrides, true));
                            }
                        }
                        return Ok((hits, true));
                    }
                    // A skipped declaration is not an implementation result.
                    (search.truncated, search.oversized_target) = flags;
                }
            }
            let reply = self.query_ready(method, params, end, cancel, cold)?;
            let returned = reply.is_object() || reply.as_array().is_some_and(|v| !v.is_empty());
            let mut hits = if search.java_type_package.is_some() {
                self.java_implementations(search, reply, end)?
            } else {
                locations(search, reply, custom, self, end)?
            };
            // Filter before counting and accepting LSP results. A reply with
            // only the interface itself must allow the local method-set lookup.
            // A direct body from the earlier definition probe is already verified.
            if search.lang == LanguageId::Go
                && matches!(
                    search.q.intent,
                    Intent::Implementations | Intent::Interfaces
                )
            {
                go::declaration_roles(search, &mut hits);
            }
            Ok((hits, returned))
        })();
        let result = result.and_then(|(hits, returned)| {
            if hits.is_empty()
                && !search.oversized_target
                && !search.truncated
                && let Some(offset) = search.factory_offset
            {
                let text = script.map_or(search.q.text, |doc| doc.text.as_str());
                if let Some(before) = text.get(..offset) {
                    let params =
                        json!({"textDocument":{"uri":uri},"position":document_position(before)});
                    let members = self.factory_targets(search, params, end)?;
                    if !members.is_empty() {
                        return Ok((members, true));
                    }
                }
            }
            Ok((hits, returned))
        });
        self.close_document()?;
        result
    }

    fn query_ready(
        &mut self,
        method: &str,
        params: Value,
        end: Instant,
        cancel: &AtomicBool,
        cold: bool,
    ) -> Result<Value> {
        let delays: &[u64] = match self.key.language.as_str() {
            "php" | "rust" | "java" if cold => &[80, 160, 320, 640, 1000, 1000],
            "go" if cold => &[80, 200, 400],
            _ => &[],
        };
        let mut delays = delays.iter();
        let mut result = self.call(method, params.clone(), end, cancel)?;
        while result.is_null() || result.as_array().is_some_and(Vec::is_empty) {
            // Intelephense and rust-analyzer signal readiness independently
            // of definition replies, including in an already-running session.
            let delay = delays.next().copied().unwrap_or_default();
            let retry = Instant::now() + Duration::from_millis(delay);
            while self.indexing != Indexing::Finished {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(RequestFailure::Cancelled.into());
                }
                let until = if self.indexing == Indexing::Running {
                    end
                } else {
                    retry.min(end)
                };
                let Some(wait) = until.checked_duration_since(Instant::now()) else {
                    break;
                };
                // No query is in flight. Ignore stale replies to cancelled requests.
                self.receive(wait.min(Duration::from_millis(50)))?;
            }
            if Instant::now() >= end {
                break;
            }
            if self.indexing == Indexing::Finished {
                self.indexing = Indexing::Unknown;
                return self.call(method, params, end, cancel);
            }
            if delay == 0 {
                break;
            }
            result = self.call(method, params.clone(), end, cancel)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_url_paths_match_canonical_roots_without_reading_or_resolving_files() {
        for (path, canonical) in [
            (r"c:\work folder\中文.go", r"\\?\C:\work folder\中文.go"),
            (
                r"\\host\share\tool\src.go",
                r"\\?\UNC\host\share\tool\src.go",
            ),
        ] {
            assert_eq!(
                windows_url_path(path).as_deref(),
                Some(Path::new(canonical))
            );
        }
        for bad in [
            r"\\?\C:\other",
            r"\\.\pipe\other",
            r"C:relative",
            r"\\nosharename",
            r"C:\dir\..\out",
            r"C:\dir\file:stream",
            r"C:\dir/name",
            r"\rooted",
            r"relative\file",
        ] {
            assert!(windows_url_path(bad).is_none(), "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn lsp_file_url_round_trips_selected_windows_root() {
        let project = tempfile::tempdir().unwrap();
        let path = Path::new("src/示例 file.go");
        let source = SourceId::project(project.path(), path).unwrap();
        let file = source.root().join(path);
        let parsed = Url::parse(&uri(&file).unwrap()).unwrap();
        assert_eq!(server_path(&parsed).unwrap(), file);
    }

    #[test]
    fn budget_clamps_and_sets_default_java_heap() {
        for (requested, limit) in [(0, MIN_MIB), (1536, 1536), (u32::MAX, MAX_MIB)] {
            let client = Client::new(Default::default(), 10).with_memory_limit(requested);
            assert_eq!(client.memory_limit_mib(), u64::from(limit));
            let java = SERVERS.iter().find(|s| s.0 == "java").unwrap().2;
            let command = default_command(java, requested);
            assert!(command.contains(&format!("-Xmx{}m", limit * 3 / 8)));
            assert_eq!(
                command.contains("--jvm-arg=-DDetectVMInstallationsJob.disabled=true"),
                cfg!(target_os = "macos")
            );
        }
    }
    #[test]
    fn picker_preserves_default_arguments_for_every_server() {
        let dir = tempfile::tempdir().unwrap();
        let path = &dir.path().join("新 'server' $1");
        for (_, _, default) in SERVERS {
            let mut expected = shell_words::split(default).unwrap();
            expected[0] = path.to_str().unwrap().to_owned();
            let line = with_executable("  ", default, path).unwrap();
            assert_eq!(HOST.split(&line).unwrap(), expected);
        }
    }

    #[test]
    fn picker_replaces_only_the_program_in_edited_commands() {
        let dir = tempfile::tempdir().unwrap();
        let path = &dir.path().join("new path/O'Brien");
        let default = "old --stdio";
        for (line, expected) in [
            ("old", vec![]),
            ("--stdio --log 'a b'", vec!["--stdio", "--log", "a b"]),
            (
                r#""/old path/bin" --flag "a b" '' '$HOME' 'a"b' a\ b"#,
                if cfg!(windows) {
                    vec!["--flag", "a b", "", "$HOME", "a\"b", "a\\", "b"]
                } else {
                    vec!["--flag", "a b", "", "$HOME", "a\"b", "a b"]
                },
            ),
        ] {
            let updated = with_executable(line, default, path).unwrap();
            let words = HOST.split(&updated).unwrap();
            assert_eq!(words[0], path.to_str().unwrap());
            assert_eq!(&words[1..], expected);
            assert_eq!(with_executable(&updated, default, path).unwrap(), updated);
        }
        assert!(with_executable("old --log 'broken", default, path).is_err());
        assert!(with_executable("", default, Path::new("/bad\nname")).is_err());
        assert!(with_executable("", default, Path::new("relative")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn picker_rejects_lossy_paths() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/bin/\xff"));
        assert!(with_executable("old --log", "old", path).is_err());
    }

    #[test]
    fn protocol_limits_and_utf16() {
        assert_eq!(byte_column("中🎵id", 3), Some(7));
        assert_eq!(byte_column("中🎵id", 2), None);
        assert!(read_packet(&mut &b"Content-Length: 999999999\r\n\r\n"[..]).is_err());
        assert_eq!(
            read_packet(&mut &b"Content-Length: 2\r\n\r\n{}"[..]).unwrap(),
            json!({})
        );
    }
}
