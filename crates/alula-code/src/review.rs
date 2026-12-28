use crate::{DiffKind, DiffRow};
use alula_core::{PatchRange, patch_ranges};

/// Git's patch defines write boundaries. A visual diff may use different anchors
/// on repeated lines, so unmatched content is navigable but never writable.
#[derive(Default)]
pub struct DiffReview {
    pub starts: Vec<usize>,
    pub ranges: Vec<PatchRange>,
    pub blocks: Vec<Option<usize>>,
    pub visible: Vec<bool>,
}
impl DiffReview {
    pub fn new(rows: &[DiffRow], patch: &[u8], ignore_space: bool) -> Self {
        let ranges = patch_ranges(patch);
        let mut blocks = vec![None; rows.len()];
        let mut starts = Vec::new();
        let mut visible = Vec::with_capacity(rows.len());
        let mut cursor = 0;
        let mut aligned = !ranges.is_empty() && !ignore_space;
        for (i, row) in rows.iter().enumerate() {
            let changed = row.kind != DiffKind::Equal
                && !(ignore_space
                    && row
                        .old
                        .as_ref()
                        .map_or("", |l| l.text.as_str())
                        .split_whitespace()
                        .eq(row
                            .new
                            .as_ref()
                            .map_or("", |l| l.text.as_str())
                            .split_whitespace()));
            visible.push(changed);
            if !changed || !aligned {
                continue;
            }
            while cursor < ranges.len() {
                let span = &ranges[cursor];
                if row.old.as_ref().is_some_and(|l| l.number >= span.old.end)
                    || row.new.as_ref().is_some_and(|l| l.number >= span.new.end)
                {
                    cursor += 1;
                } else {
                    break;
                }
            }
            if ranges.get(cursor).is_some_and(|span| {
                row.old
                    .as_ref()
                    .is_none_or(|l| span.old.contains(&l.number))
                    && row
                        .new
                        .as_ref()
                        .is_none_or(|l| span.new.contains(&l.number))
            }) {
                if starts.len() == cursor {
                    starts.push(i);
                }
                blocks[i] = Some(cursor);
            } else {
                aligned = false;
            }
        }
        if aligned && starts.len() == ranges.len() {
            return Self {
                starts,
                ranges,
                blocks,
                visible,
            };
        }
        starts.clear();
        blocks.fill(None);
        for (i, &changed) in visible.iter().enumerate() {
            if changed {
                if i == 0 || !visible[i - 1] {
                    starts.push(i);
                }
                blocks[i] = Some(starts.len() - 1);
            }
        }
        Self {
            starts,
            ranges: vec![],
            blocks,
            visible,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_navigation_target_per_git_hunk() {
        let rows = crate::diff("one\nsame\nend\n", "two\nsame\n   end  \n");
        let patch = b"@@ -1,3 +1,3 @@\n-one\n+two\n same\n-end\n+   end  \n";
        let review = DiffReview::new(&rows, patch, false);
        assert_eq!(review.blocks, [Some(0), None, Some(0)]);
        assert_eq!(review.starts, [0]);
        assert_eq!(review.ranges.len(), 1);
        let filtered = DiffReview::new(&rows, patch, true);
        assert!(filtered.ranges.is_empty());
        assert_eq!(filtered.visible, [true, false, false]);
        let stale = DiffReview::new(&rows, b"@@ -2 +2 @@\n", false);
        assert!(stale.ranges.is_empty());
        assert_eq!(stale.starts, [0, 2]);
    }
    #[test]
    fn whole_file_addition_and_deletion_remain_navigable() {
        for (before, after, header) in [("", "a\n", "@@ -0,0 +1 @@"), ("a\n", "", "@@ -1 +0,0 @@")]
        {
            let review = DiffReview::new(&crate::diff(before, after), header.as_bytes(), false);
            assert_eq!(review.ranges.len(), 1);
            assert_eq!(review.starts, [0]);
        }
    }
}
