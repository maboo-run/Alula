//! Only syntax is reusable across different gestures. Every query still
//! resolves imports, checked destinations and server replies afresh.
use super::*;
use std::sync::{Arc, Mutex};
use tree_sitter::Tree;

#[derive(Clone, Default)]
pub(super) struct Analysis {
    pub symbols: Arc<Vec<Symbol>>,
    pub tree: Option<Tree>,
}

/// Retain one bounded, immutable document per window, shared by hover,
/// keyboard and pointer workers. Never hold the lock while parsing.
#[derive(Default)]
pub struct AnalysisCache(Mutex<Option<(SourceId, Revision, Analysis)>>);

pub struct Scan<'a> {
    pub mib: u32,
    pub cache: &'a AnalysisCache,
}

impl AnalysisCache {
    pub(super) fn analyze(
        &self,
        source: &SourceId,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<Analysis> {
        check_cancel(cancel)?;
        let revision = (text.len() <= 128 * 1024).then(|| Revision::of(text));
        if let Some(revision) = revision
            && let Ok(last) = self.0.lock()
            && let Some((id, rev, parsed)) = &*last
            && id == source
            && *rev == revision
        {
            return Ok(parsed.clone());
        }
        let lang = LanguageId::detect(source.path());
        let tree = (matches!(lang, LanguageId::Java | LanguageId::Thrift)
            || lang.compatible(LanguageId::JavaScript))
        .then(|| crate::syntax::parse_source(source.path(), text, cancel))
        .transpose()?;
        let symbols = crate::syntax::parsed_symbols(source.path(), text, cancel, tree.as_ref())?;
        let parsed = Analysis {
            symbols: Arc::new(symbols),
            tree,
        };
        check_cancel(cancel)?;
        if let Some(revision) = revision
            && parsed.symbols.len() <= 8192
            && let Ok(mut last) = self.0.lock()
        {
            *last = Some((source.clone(), revision, parsed.clone()));
        }
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_only_the_same_document_and_exact_content() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp2 = tempfile::tempdir().unwrap();
        let cache = AnalysisCache::default();
        let cancel = AtomicBool::new(false);
        for (path, text) in [
            ("Example.java", "class Example { int x; }"),
            ("example.thrift", "struct Response {}"),
            ("app.go", "package app\nfunc Run() {}"),
            ("view.ts", "interface View { id: string }"),
            ("lib.rs", "fn work() {}"),
            ("example.py", "def run(): pass"),
        ] {
            let path = Path::new(path);
            let source = SourceId::project(tmp.path(), path).unwrap();
            let other = SourceId::project(tmp2.path(), path).unwrap();
            let get = |source, text| cache.analyze(source, text, &cancel).unwrap();
            let first = get(&source, text);
            assert!(!first.symbols.is_empty());
            assert!(Arc::ptr_eq(&first.symbols, &get(&source, text).symbols));
            assert!(!Arc::ptr_eq(&first.symbols, &get(&other, text).symbols));
            let changed = format!(" {text}");
            let next = get(&other, &changed);
            assert!(!Arc::ptr_eq(&first.symbols, &next.symbols));
            assert_eq!(
                *next.symbols,
                crate::document_symbols(path, &changed, &cancel).unwrap()
            );
            assert!(
                cache
                    .analyze(&other, &changed, &AtomicBool::new(true))
                    .is_err()
            );
        }
    }
}
