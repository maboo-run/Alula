//! A bounded negative filter. Only a missing trigram in an
//! unchanged file can rule out a match. Hits always come from live source.
use crate::files::{check_cancel, read_into};
use alula_platform::fs::{BatchReader, FileStamp};
use anyhow::Result;
#[cfg(unix)]
use std::{fs::File, os::unix::fs::FileExt};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};

pub(crate) const BATCH: usize = 256;
const MAX_FILES: usize = 512 * 1024;
const MAX_BYTES: usize = 96 * 1024 * 1024;

#[derive(Clone)]
pub struct TextIndex {
    inner: Arc<Index>,
    inventory: Option<Arc<Vec<PathBuf>>>,
    slots: Option<Arc<[u32]>>,
}

struct Index {
    original_count: usize,
    blocks: Box<[OnceLock<Block>]>,
    files: AtomicUsize,
    bytes: AtomicUsize,
    searches: AtomicUsize,
    #[cfg(unix)]
    store: OnceLock<File>,
    stored: AtomicUsize,
}

struct Block {
    entries: Box<[Option<Entry>]>,
    bits: Bits,
}

enum Bits {
    Inline(Box<[u8]>),
    #[cfg(unix)]
    Stored {
        offset: u64,
        len: usize,
    },
}

// A search worker visits neighboring paths together. Only keep its current
// block (at most 512 KiB), never the entire bitmap file.
#[derive(Default)]
pub(crate) struct Page {
    #[cfg(unix)]
    block: Option<usize>,
    #[cfg(unix)]
    data: Vec<u8>,
}

struct Entry {
    stamp: FileStamp,
    start: u32,
    words: u32,
}

impl std::fmt::Debug for TextIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextIndex")
            .field("files", &self.len())
            .field("bytes", &self.bytes())
            .finish()
    }
}

// A collision costs a read, never a missed match. Fold ASCII before hashing.
fn grams(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.windows(3).map(|g| {
        let packed = u32::from_le_bytes([g[0], g[1], g[2], 0]) | 0x202020;
        packed.wrapping_mul(0x9e3779b1)
    })
}

fn mark(bits: &mut [u8], bytes: &[u8]) {
    let shift = (bits.len() as u32 * 8).leading_zeros() + 1;
    for hash in grams(bytes) {
        let bit = (hash >> shift) as usize;
        bits[bit / 8] |= 1 << (bit % 8);
    }
}

impl TextIndex {
    pub fn new(file_count: usize) -> Self {
        Self::allocate(file_count, None)
    }

    /// Share the project's sorted file list so insertions and removals can
    /// be reconciled during a search without reading all the files again.
    pub fn for_inventory(files: Arc<Vec<PathBuf>>) -> Self {
        Self::allocate(files.len(), Some(files))
    }

    pub fn inventory(&self) -> Option<&[PathBuf]> {
        self.inventory.as_deref().map(Vec::as_slice)
    }

    /// Replace the inventory without pinning two full path lists. Existing
    /// searches retain their own snapshot until cancellation or completion.
    pub fn realign(&mut self, files: Arc<Vec<PathBuf>>) -> bool {
        let Some(old) = &self.inventory else {
            return false;
        };
        if Arc::ptr_eq(old, &files) {
            return true;
        }
        let original = self.inner.original_count;
        let tolerance = (original / 10).max(16);
        if files.is_empty() || files.len().abs_diff(original) > tolerance {
            return false;
        }
        let mut slots = Vec::with_capacity(files.len().min(MAX_FILES));
        let mut previous = old.iter().take(MAX_FILES).enumerate().peekable();
        let mut missing = 0;
        for path in files.iter().take(MAX_FILES) {
            let slot = loop {
                let Some(&(i, candidate)) = previous.peek() else {
                    break u32::MAX;
                };
                if path.as_os_str() == candidate.as_os_str() {
                    previous.next();
                    break self.slots.as_ref().map_or(i as u32, |map| map[i]);
                }
                if candidate >= path {
                    break u32::MAX;
                }
                previous.next();
            };
            missing += usize::from(slot == u32::MAX);
            if missing > tolerance {
                return false;
            }
            slots.push(slot);
        }
        self.inventory = Some(files);
        self.slots = Some(slots.into());
        true
    }

    fn allocate(file_count: usize, inventory: Option<Arc<Vec<PathBuf>>>) -> Self {
        let count = file_count.min(MAX_FILES);
        let blocks: Box<[_]> = (0..count.div_ceil(BATCH))
            .map(|_| OnceLock::new())
            .collect();
        let bytes = size_of::<Index>() + size_of_val(&*blocks) + count * size_of::<Option<Entry>>();
        Self {
            inventory,
            slots: None,
            inner: Arc::new(Index {
                original_count: file_count,
                blocks,
                files: AtomicUsize::new(0),
                bytes: AtomicUsize::new(bytes),
                searches: AtomicUsize::new(0),
                #[cfg(unix)]
                store: OnceLock::new(),
                stored: AtomicUsize::new(0),
            }),
        }
    }

    pub fn len(&self) -> usize {
        self.inner.files.load(Relaxed)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Includes space reserved for entries in unfinished blocks.
    pub fn bytes(&self) -> usize {
        self.inner.bytes.load(Relaxed)
    }

    /// Index allocations including reserved entries, excluding shared paths,
    /// worker scratch space and blocks backed by the temporary file.
    pub fn heap_bytes(&self) -> usize {
        self.bytes().saturating_sub(self.inner.stored.load(Relaxed))
            + self.slots.as_deref().map_or(0, size_of_val)
    }

    pub fn build(
        root: &Path,
        files: &[PathBuf],
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let index = Self::new(files.len());
        index.populate(root, files, limit, cancel)?;
        Ok(index)
    }

    /// Run once in the background. Publish complete blocks independently so
    /// the foreground never has to wait for construction or take a write lock.
    pub fn populate(
        &self,
        root: &Path,
        files: &[PathBuf],
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<()> {
        check_cancel(cancel)?;
        // Create on the builder, never on the UI thread. The anonymous file
        // contains only filters, and closes with the last in-flight search.
        #[cfg(unix)]
        if self.inner.blocks.len() > 16 {
            self.inner
                .store
                .set(tempfile::tempfile()?)
                .map_err(|_| anyhow::anyhow!("index already initialized"))?;
        }
        let next = AtomicUsize::new(0);
        let run = || -> Result<()> {
            let mut reader = BatchReader::new(root);
            let mut buffer = Vec::new();
            let mut bits = Vec::new();
            loop {
                let i = next.fetch_add(1, Relaxed);
                let Some(block) = self.inner.blocks.get(i) else {
                    break;
                };
                let Some(paths) = files.get(i * BATCH..) else {
                    break;
                };
                let paths = &paths[..paths.len().min(BATCH)];
                let mut entries = Vec::with_capacity(paths.len());
                bits.clear();
                for path in paths {
                    check_cancel(cancel)?;
                    while self.inner.searches.load(Relaxed) != 0 {
                        check_cancel(cancel)?;
                        thread::sleep(Duration::from_millis(15));
                    }
                    let entry = reader.open(path).ok().and_then(|(file, stamp)| {
                        if stamp.size() > limit as u64 {
                            return None;
                        }
                        read_into(file, stamp.size(), limit, &mut buffer).ok()?;
                        self.add(stamp, &buffer, &mut bits)
                    });
                    entries.push(entry);
                }
                check_cancel(cancel)?;
                let count = entries.iter().flatten().count();
                let bits = self.publish(&mut bits)?;
                if block
                    .set(Block {
                        entries: entries.into_boxed_slice(),
                        bits,
                    })
                    .is_ok()
                {
                    self.inner.files.fetch_add(count, Relaxed);
                }
                if self.bytes() >= MAX_BYTES {
                    break;
                }
            }
            Ok(())
        };
        // Reserve at least half the logical cores for the app and other work.
        let workers = thread::available_parallelism()
            .map_or(1, |n| (n.get() / 2).clamp(1, 4))
            .min(self.inner.blocks.len().div_ceil(4).max(1));
        thread::scope(|scope| {
            let tasks: Vec<_> = (1..workers).map(|_| scope.spawn(run)).collect();
            run()?;
            for task in tasks {
                task.join().expect("text index worker")?;
            }
            Ok(())
        })
    }

    fn publish(&self, bits: &mut Vec<u8>) -> Result<Bits> {
        #[cfg(unix)]
        if let Some(store) = self.inner.store.get() {
            let len = bits.len();
            let offset = self.inner.stored.fetch_add(len, Relaxed) as u64;
            store.write_all_at(bits, offset)?;
            return Ok(Bits::Stored { offset, len });
        }
        Ok(Bits::Inline(std::mem::take(bits).into_boxed_slice()))
    }

    fn add(&self, stamp: FileStamp, bytes: &[u8], bits: &mut Vec<u8>) -> Option<Entry> {
        let start = bits.len() as u32;
        if bytes.len() < 3 || bytes.contains(&0) {
            return Some(Entry {
                stamp,
                start,
                words: 0,
            });
        }
        // One bit per byte at most on average for ordinary source, bounded
        // for generated files. More collisions merely admit more candidates.
        let words = bytes.len().div_ceil(128).next_power_of_two().clamp(4, 256);
        self.inner
            .bytes
            .try_update(Relaxed, Relaxed, |n| {
                let total = n + words * size_of::<u64>();
                (total <= MAX_BYTES).then_some(total)
            })
            .ok()?;
        bits.resize(bits.len() + words * 8, 0);
        let filter = &mut bits[start as usize..];
        mark(filter, bytes);
        // Unicode simple folding lets ASCII 'k' and 's' match these two
        // non-ASCII characters. Include their neighboring trigrams too.
        if !bytes.is_ascii()
            && let Ok(text) = std::str::from_utf8(bytes)
            && (text.contains('K') || text.contains('ſ'))
        {
            mark(filter, text.replace('K', "k").replace('ſ', "s").as_bytes());
        }
        Some(Entry {
            stamp,
            start,
            words: words as u32,
        })
    }

    pub(crate) fn probe(&self, word: Option<&str>, case_sensitive: bool) -> Probe<'_> {
        self.inner.searches.fetch_add(1, Relaxed);
        let hashes = word
            .filter(|s| case_sensitive || s.is_ascii())
            .map(|s| grams(s.as_bytes()).take(32).collect())
            .unwrap_or_default();
        Probe {
            index: &self.inner,
            slots: self.slots.as_deref(),
            hashes,
        }
    }
}

pub(crate) struct Probe<'a> {
    index: &'a Index,
    slots: Option<&'a [u32]>,
    hashes: Vec<u32>,
}

impl Probe<'_> {
    pub fn miss(&self, slot: usize, page: &mut Page) -> Option<&FileStamp> {
        #[cfg(not(unix))]
        let _ = page;
        if self.hashes.is_empty() {
            return None;
        }
        let slot = match self.slots {
            Some(slots) => *slots.get(slot)? as usize,
            None => slot,
        };
        let block = self.index.blocks.get(slot / BATCH)?.get()?;
        let entry = block.entries.get(slot % BATCH)?.as_ref()?;
        if entry.words == 0 {
            return Some(&entry.stamp);
        }
        let bits = match &block.bits {
            Bits::Inline(bits) => bits.as_ref(),
            #[cfg(unix)]
            Bits::Stored { offset, len } => {
                if page.block != Some(slot / BATCH) {
                    page.block = None;
                    page.data.resize(*len, 0);
                    self.index
                        .store
                        .get()?
                        .read_exact_at(&mut page.data, *offset)
                        .ok()?;
                    page.block = Some(slot / BATCH);
                }
                &page.data
            }
        };
        let shift = (entry.words * 64).leading_zeros() + 1;
        for hash in &self.hashes {
            let bit = hash >> shift;
            if bits[(entry.start + bit / 8) as usize] & (1 << (bit % 8)) == 0 {
                return Some(&entry.stamp);
            }
        }
        None
    }
}

impl Drop for Probe<'_> {
    fn drop(&mut self) {
        self.index.searches.fetch_sub(1, Relaxed);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn unavailable_bitmap_falls_back_to_live_reads() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a"), "filler").unwrap();
        let index = TextIndex::new(4097);
        index
            .populate(root.path(), &["a".into()], 128, &AtomicBool::new(false))
            .unwrap();
        let probe = index.probe(Some("needle"), true);
        assert!(probe.miss(0, &mut Page::default()).is_some());
        index.inner.store.get().unwrap().set_len(0).unwrap();
        assert!(probe.miss(0, &mut Page::default()).is_none());
    }
}
