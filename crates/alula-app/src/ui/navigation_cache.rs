//! A project tab keeps only recent, complete LSP answers. All disk checks
//! and digest computation happen on the navigation worker, never in a frame.
use alula_code::navigation;
use navigation::{Evidence, Intent, Resolution, Revision, SourceId, lsp::Phase};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const MAX_ENTRIES: usize = 32;
const MAX_AGE: Duration = Duration::from_secs(600);
const MAX_TARGETS: usize = 64;
const MAX_LABEL_BYTES: usize = 64 * 1024;

#[derive(Clone, PartialEq)]
struct Key {
    source: SourceId,
    revision: Revision,
    start: usize,
    intent: Intent,
}

impl Key {
    fn new(source: &SourceId, text: &str, offset: usize, intent: Intent) -> Option<Self> {
        source.git_path()?;
        // Vue also navigates module paths and punctuation in template tags.
        let start = if alula_code::LanguageId::detect(source.path()) == alula_code::LanguageId::Vue
        {
            offset
        } else {
            text.get(..offset)?
                .trim_end_matches(navigation::is_identifier)
                .len()
        };
        Some(Self {
            source: source.clone(),
            revision: Revision::of(text),
            start,
            intent,
        })
    }
}

struct Entry {
    key: Key,
    saved: Instant,
    result: Arc<Resolution>,
}

type Entries = Arc<Mutex<VecDeque<Entry>>>;

#[derive(Default)]
pub(super) struct Jumps {
    entries: Entries,
    refresh: Arc<AtomicBool>,
}

impl Drop for Jumps {
    fn drop(&mut self) {
        self.stop_refresh();
    }
}

impl Jumps {
    pub fn stop_refresh(&self) {
        self.refresh.store(true, Ordering::Relaxed);
    }

    pub fn clear(&mut self) {
        // Retire the whole generation, including any writer still in flight.
        *self = Self::default();
    }

    pub fn request(&mut self) -> Request {
        self.stop_refresh();
        self.refresh = Arc::new(AtomicBool::new(false));
        Request {
            entries: self.entries.clone(),
            cancel: self.refresh.clone(),
        }
    }
}

pub(super) struct Request {
    entries: Entries,
    // A single cached destination opens a file and cancels the UI request.
    // Keep its refresh alive until a newer query, tab switch or invalidation.
    pub cancel: Arc<AtomicBool>,
}

pub(super) struct Lookup<'a> {
    request: &'a Request,
    key: Key,
    limit: usize,
}

impl Request {
    pub fn lookup(
        &self,
        server: Option<&navigation::lsp::Client>,
        source: &SourceId,
        text: &str,
        offset: usize,
        intent: Intent,
    ) -> Option<Lookup<'_>> {
        let server = server.filter(|s| s.enabled_for(source.path()))?;
        let limit = server.file_limit_bytes();
        if text.len() > limit || server.config().language_for(source.path()).is_some() {
            return None;
        }
        Some(Lookup {
            request: self,
            key: Key::new(source, text, offset, intent)?,
            limit,
        })
    }
}

impl Lookup<'_> {
    pub fn read(&self) -> Option<Resolution> {
        let result = {
            let entries = self.request.entries.lock().ok()?;
            let entry = entries
                .iter()
                .find(|e| e.key == self.key && e.saved.elapsed() < MAX_AGE)?;
            entry.result.clone()
        };
        let mut files = HashMap::new();
        files.insert(&self.key.source, self.key.revision);
        for target in &result.targets {
            if files
                .insert(&target.source, target.revision)
                .is_some_and(|r| r != target.revision)
            {
                return None;
            }
        }
        // A changed or missing destination invalidates the entire list,
        // including the case where only a non-selected candidate changed.
        for (source, revision) in files {
            if self.request.cancel.load(Ordering::Relaxed)
                || Revision::of(&source.read(self.limit).ok()?) != revision
            {
                return None;
            }
        }
        Some((*result).clone())
    }

    pub fn update(&self, result: &Resolution) {
        let Some(report) = &result.server else { return };
        if !matches!(
            report.phase,
            Phase::Matched | Phase::Empty | Phase::MissingPackage
        ) {
            return;
        }
        let Ok(mut entries) = self.request.entries.lock() else {
            return;
        };
        if self.request.cancel.load(Ordering::Relaxed) {
            return;
        }
        entries.retain(|e| e.key != self.key && e.saved.elapsed() < MAX_AGE);
        if report.phase != Phase::Matched
            || result.truncated
            || !result.deferred.is_empty()
            || !(1..=MAX_TARGETS).contains(&result.targets.len())
            || result
                .targets
                .iter()
                .any(|t| t.evidence != Evidence::LanguageServer || t.source.git_path().is_none())
            || result
                .targets
                .iter()
                .map(|t| t.line.len())
                .chain(result.method_labels.values().map(String::len))
                .sum::<usize>()
                > MAX_LABEL_BYTES
        {
            return;
        }
        entries.push_front(Entry {
            key: self.key.clone(),
            saved: Instant::now(),
            result: Arc::new(result.clone()),
        });
        entries.truncate(MAX_ENTRIES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use navigation::{
        Position, Role, Target,
        lsp::{Client, Report},
    };
    use std::path::Path;

    #[test]
    fn cached_jumps_check_intent_revision_every_destination_and_request_lifetime() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let text = "package 示例\nfunc run() { store.Flush(); db.Flush() }\n";
        let method = "package 示例\nfunc (d Disk) Flush() {}\n";
        let source = SourceId::project(root, Path::new("call.go")).unwrap();
        std::fs::write(root.join("call.go"), text).unwrap();
        let mut r = Resolution {
            deferred: Vec::new(),
            name: "Flush".into(),
            intent: Intent::Implementations,
            server: Some(Arc::new(Report {
                phase: Phase::Matched,
                language: "go".into(),
                detail: String::new(),
            })),
            truncated: false,
            method_labels: Default::default(),
            targets: ["disk.go", "mem.go"]
                .map(|file| {
                    std::fs::write(root.join(file), method).unwrap();
                    Target {
                        source: SourceId::project(root, Path::new(file)).unwrap(),
                        revision: Revision::of(method),
                        position: Position::at(method, method.find("Flush").unwrap()).unwrap(),
                        line: method.into(),
                        role: Role::Implementation,
                        evidence: Evidence::LanguageServer,
                    }
                })
                .into(),
        };
        let server = Client::new(Default::default(), 2);
        let mut cache = Jumps::default();
        let req = cache.request();
        let at = text.find("Flush").unwrap();
        let query = |s: &str, i, intent| req.lookup(Some(&server), &source, s, i, intent).unwrap();
        let first = query(text, at, Intent::Implementations);
        first.update(&r);
        assert!(query(text, at + 3, r.intent).read().is_some());
        assert!(query(text, at, Intent::Declaration).read().is_none());
        assert!(query(text, at, Intent::Interfaces).read().is_none());
        assert!(
            query(text, text.rfind("Flush").unwrap(), r.intent)
                .read()
                .is_none()
        );
        assert!(
            query(&format!("{text}// edit"), at, r.intent)
                .read()
                .is_none()
        );
        std::fs::write(root.join("mem.go"), "changed").unwrap();
        assert!(first.read().is_none());
        std::fs::write(root.join("mem.go"), method).unwrap();
        first.update(&r);
        req.entries.lock().unwrap()[0].saved -= MAX_AGE;
        assert!(first.read().is_none());
        first.update(&r);
        r.truncated = true;
        first.update(&r);
        assert!(first.read().is_none());
        r.truncated = false;
        let newer = cache.request();
        first.update(&r);
        assert!(newer.entries.lock().unwrap().is_empty());
        let latest = newer
            .lookup(Some(&server), &source, text, at, r.intent)
            .unwrap();
        latest.update(&r);
        assert!(latest.read().is_some());
        for i in 0..MAX_ENTRIES {
            let input = format!("{text}// revision {i}");
            newer
                .lookup(Some(&server), &source, &input, at, r.intent)
                .unwrap()
                .update(&r);
        }
        assert_eq!(newer.entries.lock().unwrap().len(), MAX_ENTRIES);
        assert!(latest.read().is_none());
        latest.update(&r);
        assert!(latest.read().is_some());
        std::fs::remove_file(root.join("disk.go")).unwrap();
        assert!(latest.read().is_none());
        cache.clear();
        latest.update(&r);
        assert!(cache.entries.lock().unwrap().is_empty());
    }
}
