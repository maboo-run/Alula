//! A type hierarchy can contain hundreds of binary dependencies. Let the
//! picker use JDT's locations and decompile only the selected class.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::{collections::HashSet, sync::Weak};

#[derive(Clone, Debug)]
pub struct JavaCandidate {
    session: Weak<ProcessGroup>,
    origin: SourceId,
    uri: String,
    line: usize,
    utf16: usize,
    name: String,
    path: PathBuf,
    display: String,
}

impl JavaCandidate {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn display(&self) -> &str {
        &self.display
    }

    fn new(session: &Session, origin: &SourceId, uri: &str, item: &Value) -> Option<Self> {
        let url = Url::parse(uri).ok()?;
        let path = virtual_documents::jdt_path(&url, virtual_documents::virtual_path(uri, &url)?)?;
        let start = item
            .pointer("/targetSelectionRange/start")
            .or_else(|| item.pointer("/range/start"))?;
        let stem = path.file_stem()?.to_str()?;
        // The source file may contain several implementors. Only use the
        // binary name for display/position hints; preserve the URI verbatim.
        let name = url
            .query()
            .and_then(|q| q.rsplit_once("%28"))
            .and_then(|(_, s)| s.strip_suffix(".class"))
            .filter(|s| !s.is_empty() && s.len() <= 240 && s.chars().all(is_identifier))
            .unwrap_or(stem)
            .to_owned();
        Some(Self {
            session: Arc::downgrade(&session.child),
            origin: origin.clone(),
            uri: uri.to_owned(),
            line: start["line"].as_u64()?.try_into().ok()?,
            utf16: start["character"].as_u64()?.try_into().ok()?,
            name,
            path,
            display: url.path().trim_start_matches('/').to_owned(),
        })
    }

    fn load(&self, session: &mut Session, search: &mut Search<'_>, end: Instant) -> Result<Target> {
        check_cancel(search.q.cancel)?;
        let mut remaining = 1;
        let Some(id) = session.virtual_target(search, &self.uri, None, end, &mut remaining)? else {
            if search.oversized_target {
                bail!(tr("依赖源码超过 LSP 单文件上限"));
            }
            bail!(tf!(
                "无法读取 {} 的依赖源码",
                "Can’t read dependency source for {}",
                self.name
            ));
        };
        let cancel = search.q.cancel;
        let doc = search
            .load_bounded(&id, Some(search.lsp_bytes))?
            .context(tr("无法校验依赖源码"))?;
        let reported = doc.lines.get(self.line).and_then(|start| {
            let line = doc.text[*start..].split('\n').next()?;
            Some(Position {
                row: self.line,
                byte: byte_column(line, self.utf16)?,
            })
        });
        let mut pos = reported;
        if doc.text.len() <= crate::syntax::MAX_SOURCE_BYTES {
            // Bytecode often has no source range. A class name may also
            // occur in comments, method names, constructors and imports.
            let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
            let short = self.name.rsplit('$').next().unwrap_or(&self.name);
            let mut matches = Vec::new();
            let mut cursor = tree.walk();
            'walk: loop {
                check_cancel(cancel)?;
                let node = cursor.node();
                if java::is_type(node)
                    && let Some(name) = node.child_by_field_name("name")
                    && (doc.text[name.byte_range()] == self.name
                        || &doc.text[name.byte_range()] == short)
                {
                    let point = name.start_position();
                    matches.push(Position {
                        row: point.row,
                        byte: point.column,
                    });
                }
                if cursor.goto_first_child() {
                    continue;
                }
                while !cursor.goto_next_sibling() {
                    if !cursor.goto_parent() {
                        break 'walk;
                    }
                }
            }
            if let [only] = matches.as_slice() {
                pos = Some(*only);
            }
        }
        let mut target = pos
            .and_then(|p| doc.target(id, p, Evidence::LanguageServer))
            .context(tr("无法定位依赖源码中的声明"))?;
        target.role = Role::Implementation;
        Ok(target)
    }
}

impl Session {
    pub(super) fn java_implementations(
        &mut self,
        search: &mut Search<'_>,
        reply: Value,
        end: Instant,
    ) -> Result<Vec<Target>> {
        let mut files = Vec::new();
        let mut seen = HashSet::new();
        let mut dependencies = Vec::new();
        let list = match reply {
            Value::Array(list) => list,
            v => vec![v],
        };
        for item in &list {
            check_cancel(search.q.cancel)?;
            let Some(raw) = item["uri"].as_str().or_else(|| item["targetUri"].as_str()) else {
                continue;
            };
            if !raw.starts_with("jdt:") {
                files.push(item.clone());
                continue;
            }
            if dependencies.len() == LIMIT {
                search.truncated = true;
                continue;
            }
            if seen.insert(raw)
                && let Some(c) = JavaCandidate::new(self, search.q.source, raw, item)
            {
                dependencies.push(c);
            }
        }
        let mut hits = locations(search, Value::Array(files), None, self, end)?;
        if hits.is_empty() && dependencies.len() == 1 && !search.truncated {
            hits.push(dependencies[0].load(self, search, end)?);
        } else {
            let package = search.java_type_package.as_deref().unwrap_or_default();
            dependencies.sort_by_cached_key(|item| {
                let pkg = item.display.rsplit('/').nth(1).unwrap_or_default();
                (
                    pkg != package,
                    item.name.contains('$'),
                    item.name.clone(),
                    item.display.clone(),
                )
            });
            search.truncated |= hits.len() + dependencies.len() > LIMIT;
            dependencies.truncate(LIMIT - hits.len());
            search.deferred = dependencies;
        }
        Ok(hits)
    }
}

impl Client {
    /// Only clients with a picker can open a deferred row. Other consumers
    /// continue to receive fully verified targets from the resolution API.
    pub fn with_deferred_java_implementations(mut self) -> Self {
        self.defer_java_types = true;
        self
    }

    pub fn resolve_java_candidate(
        &self,
        item: &JavaCandidate,
        cancel: &AtomicBool,
    ) -> Result<Resolution> {
        check_cancel(cancel)?;
        let mut guard = self
            .session
            .lock()
            .map_err(|_| anyhow::anyhow!(tr("语言服务不可用")))?;
        let session = guard
            .as_mut()
            .filter(|s| {
                item.session.ptr_eq(&Arc::downgrade(&s.child))
                    && s.key.root == item.origin.project_root()
            })
            .context(tr("语言服务已切换或释放，请重新查找实现"))?;
        check_cancel(cancel)?;
        let q = Query {
            source: &item.origin,
            text: "",
            offset: 0,
            intent: Intent::Implementations,
            cancel,
        };
        let mut search = Search::document(q, None, &[], 4);
        // The selected type can live inside the very class file the user
        // queried. Do not let an empty caller stand in for its real snapshot.
        search.docs.clear();
        search.lsp_bytes = self.file_limit_bytes();
        self.update(
            Phase::Querying,
            "java",
            tf!("正在读取 {}", "Reading {}", item.name),
        );
        let result = item.load(session, &mut search, Instant::now() + self.timeout);
        session.last_used = Instant::now();
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            self.update(Phase::Ready, "java", tr("已取消查询").into());
            return Err(RequestFailure::Cancelled.into());
        }
        let target = result.inspect_err(|e| {
            self.update(Phase::Failed, "java", e.to_string());
        })?;
        let report = self.update(
            Phase::Matched,
            "java",
            tf!("已读取 {}", "Loaded {}", item.name),
        );
        Ok(Resolution {
            server: Some(report),
            name: item.name.clone(),
            intent: Intent::Implementations,
            targets: vec![target],
            deferred: vec![],
            method_labels: Default::default(),
            truncated: false,
        })
    }
}
