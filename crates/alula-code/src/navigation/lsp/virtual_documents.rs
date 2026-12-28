//! Server-owned URIs are opaque protocol identifiers, never local paths.
//! Limit both retained snapshots and fan-out from a single references query.
use super::*;
use alula_platform::i18n::tr;
use std::collections::VecDeque;

const CACHE_BYTES: usize = 16 * 1024 * 1024;
const CACHE_COUNT: usize = 128;
pub(super) const FETCH_LIMIT: usize = 12;

#[derive(Default)]
pub(super) struct Cache(VecDeque<(SourceId, usize)>);

impl Cache {
    fn get(&mut self, uri: &str) -> Option<SourceId> {
        let i = self
            .0
            .iter()
            .position(|(id, _)| id.virtual_uri() == Some(uri))?;
        let entry = self.0.remove(i)?;
        let id = entry.0.clone();
        self.0.push_back(entry);
        Some(id)
    }
    fn insert(&mut self, id: SourceId, size: usize) {
        let mut total = self.0.iter().map(|(_, n)| n).sum::<usize>() + size;
        while self.0.len() >= CACHE_COUNT || total > CACHE_BYTES {
            let Some((_, n)) = self.0.pop_front() else {
                break;
            };
            total -= n;
        }
        self.0.push_back((id, size));
    }
}

pub(super) fn virtual_path<'a>(raw: &str, url: &'a Url) -> Option<&'a Path> {
    let file = url.path_segments()?.next_back()?;
    let path = Path::new(file);
    (raw.len() <= 16384
        && !raw.chars().any(char::is_control)
        && source::safe(path)
        && file.len() <= 240
        && !file.contains(['\\', ':']))
    .then_some(path)
}

pub(super) fn jdt_path(url: &Url, path: &Path) -> Option<PathBuf> {
    (url.scheme() == "jdt"
        && url.host_str() == Some("contents")
        && matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("java" | "class")
        ))
    .then(|| path.with_extension("java"))
}

impl Session {
    pub(super) fn virtual_target(
        &mut self,
        search: &mut Search<'_>,
        raw: &str,
        custom: Option<&config::Language>,
        end: Instant,
        remaining: &mut usize,
    ) -> Result<Option<SourceId>> {
        let Ok(url) = Url::parse(raw) else {
            return Ok(None);
        };
        let Some(path) = virtual_path(raw, &url) else {
            return Ok(None);
        };
        let (method, path) = if let Some(v) = custom.and_then(|c| c.virtual_documents.as_ref()) {
            if url.scheme() != v.scheme || !custom.is_some_and(|c| c.matches(path)) {
                return Ok(None);
            }
            (v.method.as_str(), path.to_owned())
        } else if self.key.language == "java"
            && let Some(path) = jdt_path(&url, path)
        {
            // Without the SourceFile attribute JDT uses the bytecode name.
            // Only the snapshot needs a Java suffix. Preserve the server URI.
            ("java/classFileContents", path)
        } else {
            return Ok(None);
        };
        if let Some(id) = self.documents.get(raw) {
            return Ok(Some(id));
        }
        if *remaining == 0 || search.exhausted() {
            search.truncated = true;
            return Ok(None);
        }
        *remaining -= 1;
        let result = self.call(method, json!({"uri":raw}), end, search.q.cancel)?;
        let Some(text) = result.as_str() else {
            return Ok(None);
        };
        if text.len() > search.lsp_bytes {
            search.oversized_target = true;
            return Ok(None);
        }
        if text.len() > MAX_BYTES - search.bytes {
            search.truncated = true;
            return Ok(None);
        }
        if text.trim().is_empty() || text.contains('\0') {
            return Ok(None);
        }
        let label = if text
            .trim_start()
            .starts_with("// Source code is decompiled")
            || text.lines().take(3).any(|l| l.contains("Decompiled by"))
        {
            tr("反编译 · 只读")
        } else {
            tr("依赖 · 只读")
        };
        let directory = tempfile::Builder::new().prefix("alula-source-").tempdir()?;
        std::fs::write(directory.path().join(&path), text)?;
        let source = VirtualSource {
            directory,
            uri: raw.to_owned(),
            revision: Revision::of(text),
            label: format!("{label} · {}", url.path().trim_start_matches('/')),
        };
        let id = search.q.source.at(Origin::Virtual(source.into()), &path)?;
        self.documents.insert(id.clone(), text.len());
        Ok(Some(id))
    }
}

// JDT can return zero, bytecode or stale positions. An annotation's name
// can also occur in Javadoc or on another declaration as a meta-annotation.
pub(super) fn java_position(
    id: &SourceId,
    doc: &Document,
    name: &str,
    reported: Option<Position>,
    annotation: bool,
    cancel: &AtomicBool,
) -> Result<Option<Position>> {
    let fallback = if annotation { None } else { reported };
    let Some(grammar) = crate::syntax::grammar(id.path()) else {
        return Ok(fallback);
    };
    let mut matches = Vec::new();
    crate::syntax::walk_symbols(
        grammar,
        &doc.text,
        cancel,
        |_| Ok(()),
        |candidate, kind, point, node| {
            if candidate == name
                && kind == SymbolKind::Definition
                && (!annotation
                    || node
                        .and_then(|n| n.parent())
                        .is_some_and(|p| p.kind() == "annotation_type_declaration"))
            {
                matches.push(Position {
                    row: point.row,
                    byte: point.column,
                });
            }
            Ok(())
        },
    )?;
    Ok(match matches.as_slice() {
        [only] => Some(*only),
        _ if reported.is_some_and(|p| matches.contains(&p)) => reported,
        _ => fallback,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_annotations_require_a_verified_coordinate_if_names_repeat() {
        let tmp = tempfile::tempdir().unwrap();
        let source = SourceId::project(tmp.path(), Path::new("Fields.java")).unwrap();
        let text = "class A { @interface Id {} }\nclass B { @interface Id {} }";
        let doc = Document::new(text.to_owned());
        let resolve = |reported| {
            java_position(&source, &doc, "Id", reported, true, &AtomicBool::new(false)).unwrap()
        };
        for offset in [text.find("Id"), text.rfind("Id")] {
            let exact = Position::at(text, offset.unwrap());
            assert_eq!(resolve(exact), exact);
        }
        assert_eq!(resolve(Some(Position::default())), None);
        assert_eq!(resolve(None), None);
    }

    #[test]
    fn lru_respects_bytes_and_count_without_invalidating_a_reader() {
        let repo = tempfile::tempdir().unwrap();
        let project = SourceId::project(repo.path(), Path::new("App.java")).unwrap();
        let make = |i: usize| {
            let doc = VirtualSource {
                directory: tempfile::tempdir().unwrap(),
                uri: format!("test:{i}"),
                label: i.to_string(),
                revision: Revision::of("class T {}"),
            };
            std::fs::write(doc.directory.path().join("T.java"), "class T {}").unwrap();
            project
                .at(Origin::Virtual(doc.into()), Path::new("T.java"))
                .unwrap()
        };
        const MAX_SIZE: usize = 2 * 1024 * 1024;
        let mut cache = Cache::default();
        for i in 0..(CACHE_BYTES / MAX_SIZE) {
            cache.insert(make(i), MAX_SIZE);
        }
        let open = cache.get("test:0").unwrap();
        cache.insert(make(9), MAX_SIZE);
        assert!(cache.get("test:1").is_none());
        assert!(cache.get("test:0").is_some());
        for i in 10..(11 + CACHE_COUNT) {
            cache.insert(make(i), 10);
        }
        assert_eq!(cache.0.len(), CACHE_COUNT);
        assert!(cache.get("test:0").is_none());
        assert_eq!(open.read(16).unwrap(), "class T {}");
    }
}
