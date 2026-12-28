use alula_platform::{LineAnchor, SavedTab};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Open {
    #[default]
    Restore,
    Preview,
    Keep,
}

#[derive(Clone, Copy)]
pub enum Close {
    One,
    Others,
    All,
    Right,
    Unpinned,
}

#[derive(Default)]
pub struct Tabs {
    paths: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    pinned: usize,
    last_used: std::collections::HashMap<PathBuf, u64>,
    sequence: u64,
    preview: Option<PathBuf>,
    pub scroll: std::collections::HashMap<PathBuf, (f32, f32)>,
    positions: std::collections::HashMap<PathBuf, usize>,
    anchors: std::collections::HashMap<PathBuf, LineAnchor>,
    // Session only. Recompute author rows from the current content on return.
    pub blame_tabs: std::collections::HashSet<PathBuf>,
    pub markdown_modes: std::collections::HashMap<PathBuf, bool>,
}

/// A drop takes the target slot without changing either tab's pin state.
fn reorder(paths: &mut Vec<PathBuf>, pinned: usize, from: &Path, to: &Path) -> bool {
    let Some(i) = paths.iter().position(|p| p == from) else {
        return false;
    };
    let Some(j) = paths.iter().position(|p| p == to) else {
        return false;
    };
    let dest = destination(i, j, pinned);
    if i == dest {
        return false;
    }
    let moved = paths.remove(i);
    paths.insert(dest, moved);
    true
}

pub fn destination(i: usize, j: usize, pinned: usize) -> usize {
    if i < pinned {
        j.min(pinned - 1)
    } else {
        j.max(pinned)
    }
}

impl Tabs {
    pub fn pinned_count(&self) -> usize {
        self.pinned
    }

    pub fn reorder(&mut self, from: &Path, to: &Path) {
        if reorder(&mut self.paths, self.pinned, from, to) && self.is_preview(from) {
            self.keep_preview();
        }
    }

    pub fn rename(&mut self, old: &Path, new: &Path) {
        fn rekey<T>(map: &mut std::collections::HashMap<PathBuf, T>, old: &Path, new: &Path) {
            if let Some(value) = map.remove(old) {
                map.insert(new.to_owned(), value);
            }
        }
        if let Some(path) = self.paths.iter_mut().find(|p| p.as_path() == old) {
            *path = new.to_owned();
        }
        if let Some(i) = self.recent.iter().position(|p| p == old) {
            self.recent.retain(|p| p != old && p != new);
            self.recent.insert(i.min(self.recent.len()), new.to_owned());
        }
        if self.is_preview(old) {
            self.preview = Some(new.to_owned());
        }
        rekey(&mut self.scroll, old, new);
        rekey(&mut self.positions, old, new);
        rekey(&mut self.anchors, old, new);
        rekey(&mut self.last_used, old, new);
        rekey(&mut self.markdown_modes, old, new);
        if self.blame_tabs.remove(old) {
            self.blame_tabs.insert(new.to_owned());
        }
    }
    /// Project-local history includes closed and replaced preview tabs.
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
    pub fn keep_preview(&mut self) {
        self.preview = None;
    }
    pub fn is_preview(&self, path: &Path) -> bool {
        self.preview.as_deref() == Some(path)
    }
    pub fn is_pinned(&self, path: &Path) -> bool {
        self.paths[..self.pinned].iter().any(|p| p == path)
    }
    pub fn remember(&mut self, path: &Path, offset: usize, text: &str) {
        if self.paths.iter().any(|p| p == path) {
            self.positions.insert(path.to_owned(), offset);
            if !path.is_absolute()
                && let Some((row, byte, line)) = line_at(text, offset)
            {
                self.anchors.insert(
                    path.to_owned(),
                    LineAnchor {
                        row,
                        byte,
                        digest: alula_code::navigation::line_digest(line),
                    },
                );
            }
        }
    }
    pub fn saved(&self, active: Option<&Path>) -> Vec<SavedTab> {
        // Preserve the active preview, other previews are transient.
        self.paths
            .iter()
            .filter(|p| !p.is_absolute() && (!self.is_preview(p) || active == Some(p.as_path())))
            .filter(|p| p.to_str().is_some())
            .map(|p| SavedTab {
                path: p.clone(),
                pinned: self.is_pinned(p),
                anchor: self.anchors.get(p).cloned(),
                markdown_preview: self.markdown_modes.get(p).copied(),
            })
            .collect()
    }
    pub fn restore(tabs: Vec<SavedTab>, files: &std::collections::HashSet<&Path>) -> Self {
        let mut out = Self::default();
        for t in tabs.into_iter().take(256) {
            if !files.contains(t.path.as_path())
                || !local_path(&t.path)
                || out.paths.contains(&t.path)
            {
                continue;
            }
            out.open(&t.path, Open::Keep);
            if t.pinned {
                out.pin(&t.path)
            }
            if let Some(mode) = t.markdown_preview {
                out.markdown_modes.insert(t.path.clone(), mode);
            }
            if let Some(anchor) = t.anchor {
                out.anchors.insert(t.path, anchor);
            }
        }
        out
    }
    pub fn anchor(&self, path: &Path) -> Option<LineAnchor> {
        if self.positions.contains_key(path) {
            None
        } else {
            self.anchors.get(path).cloned()
        }
    }
    pub fn offset(&self, path: &Path) -> usize {
        self.positions.get(path).copied().unwrap_or_default()
    }
    pub fn open(&mut self, path: &Path, mode: Open) {
        if local_path(path) {
            self.recent.retain(|p| p != path);
            self.recent.insert(0, path.to_owned());
            self.recent.truncate(32);
        }
        self.sequence += 1;
        self.last_used.insert(path.to_owned(), self.sequence);
        if self.paths.iter().any(|p| p == path) {
            if mode == Open::Keep && self.is_preview(path) {
                self.preview = None
            }
            return;
        }
        if mode == Open::Preview
            && let Some(old) = self.preview.take()
        {
            self.close(&old);
        }
        self.paths.push(path.to_owned());
        if mode == Open::Preview {
            self.preview = Some(path.to_owned())
        }
    }
    pub fn trim(&mut self, limit: usize, protected: impl Fn(&Path) -> bool) {
        while limit > 0 && self.paths.len() > limit {
            let Some(oldest) = self
                .paths
                .iter()
                .skip(self.pinned)
                .filter(|p| !protected(p))
                .min_by_key(|p| self.last_used.get(*p))
                .cloned()
            else {
                break;
            };
            self.close(&oldest);
        }
    }
    pub fn closing(&self, path: &Path, mode: Close) -> Vec<PathBuf> {
        let Some(at) = self.paths.iter().position(|p| p == path) else {
            return vec![];
        };
        self.paths
            .iter()
            .enumerate()
            .filter(|(i, _)| match mode {
                Close::One => *i == at,
                Close::Others => *i != at,
                Close::All => true,
                Close::Right => *i > at,
                Close::Unpinned => *i >= self.pinned,
            })
            .map(|(_, p)| p.clone())
            .collect()
    }
    pub fn close(&mut self, path: &Path) -> Option<PathBuf> {
        let i = self.paths.iter().position(|p| p == path)?;
        self.paths.remove(i);
        self.scroll.remove(path);
        self.positions.remove(path);
        self.last_used.remove(path);
        self.anchors.remove(path);
        self.markdown_modes.remove(path);
        self.blame_tabs.remove(path);
        if i < self.pinned {
            self.pinned -= 1
        }
        if self.is_preview(path) {
            self.preview = None
        }
        self.paths.get(i).or_else(|| self.paths.last()).cloned()
    }
    pub fn pin(&mut self, path: &Path) {
        let Some(i) = self.paths.iter().position(|p| p == path) else {
            return;
        };
        let p = self.paths.remove(i);
        if self.is_preview(path) {
            self.preview = None
        }
        if i < self.pinned {
            self.pinned -= 1;
            self.paths.insert(self.pinned, p);
        } else {
            self.paths.insert(self.pinned, p);
            self.pinned += 1;
        }
    }
}

pub fn local_path(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c|matches!(c,std::path::Component::Normal(n) if !n.eq_ignore_ascii_case(std::ffi::OsStr::new(".git"))))
}

fn line_at(text: &str, offset: usize) -> Option<(usize, usize, &str)> {
    let at = alula_code::navigation::Position::at(text, offset)?;
    Some((
        at.row,
        at.byte,
        text[offset - at.byte..].split('\n').next()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_close_targets_context_tab_and_preserves_pin_order() {
        let mut t = Tabs::default();
        let [a, b, c] = ["a", "b", "c"].map(PathBuf::from);
        for p in [&a, &b, &c] {
            t.open(p, Open::Keep);
        }
        t.pin(&b);
        assert_eq!(t.closing(&a, Close::Others), [b.clone(), c.clone()]);
        assert_eq!(t.closing(&a, Close::Right), [c]);
        for p in t.closing(&a, Close::Unpinned) {
            t.close(&p);
        }
        assert_eq!(t.paths(), &[b]);
        assert!(t.closing(&a, Close::All).is_empty());
    }
    #[test]
    fn checkpoint_only_restores_valid_local_documents() {
        let mut tabs = Tabs::default();
        let file = Path::new("src/中文.go");
        let preview = Path::new("docs/preview.md");
        tabs.open(file, Open::Keep);
        tabs.open(Path::new("/external/src/a.go"), Open::Keep);
        tabs.pin(file);
        tabs.open(preview, Open::Preview);
        let text = "first\r\n中文 line\n";
        tabs.remember(file, "first\r\n中".len(), text);
        assert_eq!(tabs.saved(Some(preview)).len(), 2);
        let mut saved = tabs.saved(Some(file));
        assert_eq!(saved.len(), 1);
        saved.extend(
            [".git/config", "../outside", "/absolute", "gone"].map(|path| SavedTab {
                path: path.into(),
                ..Default::default()
            }),
        );
        let files = [
            file,
            Path::new(".git/config"),
            Path::new("../outside"),
            Path::new("/absolute"),
        ]
        .into_iter()
        .collect();
        let restored = Tabs::restore(saved, &files);
        assert_eq!(restored.paths(), &[file.to_path_buf()]);
        assert!(restored.is_pinned(file));
        let anchor = restored.anchor(file).unwrap();
        assert_eq!((anchor.row, anchor.byte), (1, 3));
        assert_eq!(
            anchor.digest,
            alula_code::navigation::line_digest("中文 line")
        );
    }
    #[test]
    fn a_preview_reuses_one_slot_and_kept_tabs_survive_replacement() {
        let mut tabs = Tabs::default();
        let (a, b, c) = (
            Path::new("a/file.rs"),
            Path::new("b/file.rs"),
            Path::new("c.rs"),
        );
        tabs.open(a, Open::Preview);
        tabs.open(b, Open::Preview);
        assert_eq!(tabs.paths(), &[b.to_owned()]);
        tabs.open(b, Open::Keep);
        tabs.open(a, Open::Preview);
        tabs.open(b, Open::Preview);
        tabs.open(c, Open::Preview);
        assert_eq!(tabs.paths(), &[b.to_owned(), c.to_owned()]);
        tabs.pin(c);
        tabs.open(a, Open::Preview);
        assert_eq!(tabs.paths(), &[c.to_owned(), b.to_owned(), a.to_owned()]);
        assert!(tabs.is_pinned(c) && tabs.is_preview(a));
        assert_eq!(tabs.close(a), Some(b.to_owned()));
        tabs.pin(c);
        assert!(!tabs.is_pinned(c));
    }
}

#[test]
fn limit_evicts_least_recently_read_unprotected_tab() {
    let mut tabs = Tabs::default();
    for name in ["a", "b", "c", "a", "d"] {
        tabs.open(Path::new(name), Open::Keep);
    }
    tabs.trim(3, |p| p == Path::new("d"));
    assert_eq!(
        tabs.paths(),
        &[PathBuf::from("a"), PathBuf::from("c"), PathBuf::from("d")]
    );
}
