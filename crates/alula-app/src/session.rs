use alula_platform::i18n::tr;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestKey {
    pub generation: u64,
    pub path: Option<PathBuf>,
}

pub struct Destination {
    pub path: PathBuf,
    pub offset: usize,
    // Follow this in both directions only for an outline jump made in preview.
    pub keep_preview: bool,
}

#[derive(Default)]
pub struct Session {
    generation: u64,
    selection: Option<PathBuf>,
    request: Option<PathBuf>,
    offset: usize,
    back: Vec<Destination>,
    forward: Vec<Destination>,
    // The parked review precedes this entry in source history. A request
    // generation cannot identify it after jumping to another file and back.
    review_depth: Option<usize>,
}
impl Session {
    pub fn invalidate(&mut self) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.generation = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn switch_repository(&mut self) {
        self.invalidate();
        self.selection = None;
        self.request = None;
        self.offset = 0;
        self.back.clear();
        self.forward.clear();
        self.review_depth = None;
    }
    pub fn mark_review_origin(&mut self) {
        self.review_depth = self.selection.as_ref().map(|_| self.back.len());
    }
    pub fn at_review_origin(&self) -> bool {
        self.review_depth == Some(self.back.len())
    }
    pub fn clear_review_origin(&mut self) {
        self.review_depth = None;
    }
    pub fn remember(&mut self, offset: usize) {
        self.offset = offset
    }
    pub fn record_cursor_move(&mut self, from: usize, to: usize) {
        if from != to
            && self.selection == self.request
            && let Some(path) = self.selection.clone()
        {
            self.remember(from);
            self.jump(path, Some(to));
        }
    }
    // A run of arrow keys is one move. If it ends where it started there
    // should be no extra stop when going back.
    pub fn extend_cursor_move(&mut self, to: usize) -> bool {
        self.remember(to);
        if self
            .back
            .last()
            .is_some_and(|d| self.selection.as_ref() == Some(&d.path) && d.offset == to)
        {
            self.back.pop();
            return false;
        }
        true
    }
    pub fn offset(&self) -> usize {
        self.offset
    }
    // A file request may fail, be superseded, or refer to a review snapshot.
    // Only a successful source load commits a destination to the reading history.
    pub fn request(&mut self, path: PathBuf) -> RequestKey {
        self.request = Some(path);
        self.invalidate();
        self.key()
    }
    pub fn rename(&mut self, old: &Path, new: &Path) {
        if self.request.as_deref() == Some(old) {
            self.request = Some(new.to_owned());
            self.invalidate();
        }
        if self.selection.as_deref() == Some(old) {
            self.selection = Some(new.to_owned());
        }
        for step in self.back.iter_mut().chain(&mut self.forward) {
            if step.path == old {
                step.path = new.to_owned();
            }
        }
    }
    pub fn retains(&self, path: &Path) -> bool {
        self.selection.as_deref() == Some(path)
            || self.request.as_deref() == Some(path)
            || self
                .back
                .iter()
                .chain(&self.forward)
                .any(|step| step.path == path)
    }
    pub fn current(&self) -> Option<PathBuf> {
        self.selection.clone()
    }
    #[cfg(test)]
    pub fn select(&mut self, path: PathBuf) -> RequestKey {
        self.jump(path, None)
    }
    // Navigation within the loaded document keeps outstanding outline and
    // blame requests valid. A fresh read always advances the key in request().
    fn activate(&mut self, path: &Path) {
        if self.selection.as_deref() != Some(path) || self.request.as_deref() != Some(path) {
            self.request = Some(path.to_owned());
            self.invalidate();
        }
    }
    pub fn jump(&mut self, path: PathBuf, offset: Option<usize>) -> RequestKey {
        self.jump_with_view(path, offset, false)
    }
    pub fn jump_with_view(
        &mut self,
        path: PathBuf,
        offset: Option<usize>,
        keep_preview: bool,
    ) -> RequestKey {
        self.activate(&path);
        if self.selection.as_ref() != Some(&path) || offset.is_some_and(|to| to != self.offset) {
            if let Some(old) = self.selection.replace(path) {
                self.back.push(Destination {
                    path: old,
                    offset: self.offset,
                    keep_preview,
                });
            }
            if self.back.len() > 80 {
                self.back.remove(0);
                self.review_depth = self.review_depth.and_then(|i| i.checked_sub(1));
            }
            self.offset = offset.unwrap_or(0);
            self.forward.clear();
        }
        self.key()
    }
    pub fn key(&self) -> RequestKey {
        RequestKey {
            generation: self.generation,
            path: self.request.clone(),
        }
    }
    pub fn accepts(&self, key: &RequestKey) -> bool {
        self.key() == *key
    }
    pub fn destination(&self, backwards: bool) -> Option<&Destination> {
        if backwards {
            self.back.last()
        } else {
            self.forward.last()
        }
    }
    pub fn navigate(
        &mut self,
        backwards: bool,
        dirty: bool,
    ) -> Result<Option<PathBuf>, &'static str> {
        if dirty {
            return Err(tr("请先保存或取消编辑，再跳转"));
        }
        Ok(if backwards {
            self.back()
        } else {
            self.forward()
        })
    }
    pub fn back(&mut self) -> Option<PathBuf> {
        let Destination {
            path,
            offset,
            keep_preview,
        } = self.back.pop()?;
        self.activate(&path);
        if let Some(old) = self.selection.replace(path.clone()) {
            self.forward.push(Destination {
                path: old,
                offset: self.offset,
                keep_preview,
            });
        }
        self.offset = offset;
        Some(path)
    }
    pub fn forward(&mut self) -> Option<PathBuf> {
        let Destination {
            path,
            offset,
            keep_preview,
        } = self.forward.pop()?;
        self.activate(&path);
        if let Some(old) = self.selection.replace(path.clone()) {
            self.back.push(Destination {
                path: old,
                offset: self.offset,
                keep_preview,
            });
        }
        self.offset = offset;
        Some(path)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_origin_tracks_nested_jumps_and_expires_with_the_history_entry() {
        let mut s = Session::default();
        s.select("before.rs".into());
        s.select("target.rs".into());
        s.mark_review_origin();
        s.jump("target.rs".into(), Some(40));
        assert!(!s.at_review_origin());
        s.back();
        assert!(s.at_review_origin());
        s.forward();
        assert!(!s.at_review_origin());
        for i in 0..80 {
            s.jump("target.rs".into(), Some(i));
        }
        while s.back().is_some() {
            assert!(!s.at_review_origin());
        }
        s.mark_review_origin();
        s.switch_repository();
        assert!(!s.at_review_origin());
    }
    #[test]
    fn dirty_navigation_does_not_change_target_or_history() {
        let mut s = Session::default();
        s.select("a.rs".into());
        let key = s.select("b.rs".into());
        assert!(s.navigate(true, true).is_err());
        assert_eq!(s.key(), key);
        assert_eq!(s.navigate(true, false).unwrap(), Some("a.rs".into()));
    }
    #[test]
    fn stale_file_and_repository_results_are_rejected() {
        let mut s = Session::default();
        let a = s.select("a.rs".into());
        let b = s.select("b.rs".into());
        assert!(!s.accepts(&a));
        assert!(s.accepts(&b));
        s.switch_repository();
        assert!(!s.accepts(&b));
    }
    #[test]
    fn navigation_preserves_back_forward_and_clears_on_new_project() {
        let mut s = Session::default();
        s.select("a.rs".into());
        s.select("b.rs".into());
        s.select("b.rs".into());
        assert_eq!(s.back(), Some("a.rs".into()));
        assert_eq!(s.forward(), Some("b.rs".into()));
        s.back();
        s.select("c.rs".into());
        assert_eq!(s.forward(), None);
        s.switch_repository();
        assert_eq!(s.back(), None);
    }
}

#[test]
fn history_retains_same_file_offsets() {
    let mut s = Session::default();
    s.select("a.go".into());
    s.remember(42);
    s.jump("a.go".into(), Some(150));
    s.select("b.go".into());
    s.back();
    assert_eq!(s.offset(), 150);
    s.back();
    assert_eq!(s.offset(), 42);
    s.forward();
    assert_eq!(s.offset(), 150);
}

#[test]
fn a_response_records_one_destination_and_reviews_do_not_pollute_history() {
    let mut s = Session::default();
    s.jump("origin.go".into(), Some(60));
    let stale = s.request("diff.go".into());
    let key = s.request("target.go".into());
    assert!(!s.accepts(&stale));
    assert!(s.accepts(&key));
    s.jump("target.go".into(), Some(99));
    assert_eq!(s.back(), Some("origin.go".into()));
    assert_eq!(s.offset(), 60);
    assert_eq!(s.forward(), Some("target.go".into()));
    assert_eq!(s.offset(), 99);
}
