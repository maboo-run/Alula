//! Reuse declaration facts only. Receiver bindings, module resolution and
//! the active cursor are recomputed per request. No lock is held while parsing.
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Default)]
struct Cache {
    entries: VecDeque<(SourceId, Revision, usize, Arc<Facts>)>,
    bytes: usize,
}

pub(super) fn declarations(id: &SourceId, doc: &Document, cancel: &AtomicBool) -> Result<Facts> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let hit = cache.lock().ok().and_then(|mut c| {
        let i = c
            .entries
            .iter()
            .position(|(src, hash, _, _)| src == id && *hash == doc.revision)?;
        let entry = c.entries.remove(i)?;
        let value = entry.3.clone();
        c.entries.push_front(entry);
        Some(value)
    });
    if let Some(value) = hit {
        let mut local = (*value).clone();
        local.namespace = Modules::read(id).name(id);
        return Ok(local);
    }
    let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
    let parsed = Facts::from_tree(id, &doc.text, tree.root_node(), None, cancel)?;
    let size = doc.text.len();
    let value = Arc::new(parsed.clone());
    if let Ok(mut c) = cache.lock() {
        c.bytes += size;
        c.entries
            .push_front((id.clone(), doc.revision, size, value));
        while c.entries.len() > 192 || c.bytes > 4 * 1024 * 1024 {
            if let Some((_, _, n, _)) = c.entries.pop_back() {
                c.bytes -= n
            }
        }
    }
    Ok(parsed)
}
