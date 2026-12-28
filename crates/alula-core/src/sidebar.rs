use crate::{Change, ConflictVersions, RefKind, Reference, Repository, Snapshot, path_from_git};
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Comparison with the remote-tracking ref from the same local snapshot.
#[derive(Clone, Debug)]
pub struct Tracking {
    pub upstream: String,
    pub behind: usize,
    pub ahead: usize,
    pub target: String,
    local_tip: String,
    unpushed: BTreeSet<String>,
}

impl Snapshot {
    pub fn tracked_branch(&self) -> Option<&Reference> {
        self.refs.iter().find(|r| {
            r.kind == RefKind::Local
                && r.name.strip_prefix("refs/heads/") == Some(&self.branch)
                && r.upstream
                    .as_deref()
                    .is_some_and(|name| name.starts_with("refs/remotes/"))
        })
    }

    /// A late remote reply cannot replace newer worktree, index or branch state.
    pub fn apply_tracking(&mut self, tracking: Tracking) -> bool {
        if !self.tracked_branch().is_some_and(|branch| {
            branch.target == tracking.local_tip
                && branch.upstream.as_ref() == Some(&tracking.upstream)
        }) {
            return false;
        }
        if let Some(remote) = self.refs.iter_mut().find(|r| r.name == tracking.upstream) {
            remote.target.clone_from(&tracking.target);
        } else {
            self.refs.push(Reference {
                name: tracking.upstream.clone(),
                target: tracking.target.clone(),
                kind: RefKind::Remote,
                upstream: None,
            });
        }
        self.review.tracking = Some(tracking);
        true
    }
}

/// Optional decorations must never prevent opening a repository.
#[derive(Clone, Debug, Default)]
pub struct ReviewStats {
    pub tracking: Option<Tracking>,
    counts: [BTreeMap<PathBuf, (usize, usize)>; 2],
    index: Option<Vec<u8>>,
    index_entries: BTreeMap<PathBuf, Vec<u8>>,
    disk: BTreeMap<PathBuf, (u64, std::time::SystemTime)>,
}
impl ReviewStats {
    pub fn lines(&self, path: &Path, staged: bool) -> Option<(usize, usize)> {
        self.counts[usize::from(staged)].get(path).copied()
    }
    pub fn unpushed(&self, id: &str) -> bool {
        self.tracking
            .as_ref()
            .is_some_and(|t| t.unpushed.contains(id))
    }
    pub fn index(&self) -> Option<&[u8]> {
        self.index.as_deref()
    }
}
impl Repository {
    fn index_diff(&self) -> anyhow::Result<Vec<u8>> {
        self.git(&[
            "diff",
            "--cached",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-z",
            "--",
        ])
    }

    pub(super) fn review_stats(
        &self,
        changes: &[Change],
        tracking: Option<(&Reference, &Reference)>,
    ) -> ReviewStats {
        let mut stats = ReviewStats::default();
        for change in changes.iter().filter(|c| c.in_scope(false)) {
            if let Ok(meta) = self.root().join(&change.path).symlink_metadata()
                && let Ok(time) = meta.modified()
            {
                stats.disk.insert(change.path.clone(), (meta.len(), time));
            }
        }
        for staged in [false, true] {
            if !changes
                .iter()
                .any(|c| c.in_scope(staged) && !c.untracked() && !c.conflicted())
            {
                continue;
            }
            if staged {
                stats.index = self.index_diff().ok();
                // --raw -z --no-renames yields separate metadata and path fields.
                // One staged path changing must not invalidate every reviewed file.
                if let Some(raw) = &stats.index {
                    let mut fields = raw.split(|b| *b == 0);
                    while let (Some(entry), Some(path)) = (fields.next(), fields.next()) {
                        if let Ok(path) = path_from_git(path) {
                            stats.index_entries.insert(path, entry.to_vec());
                        }
                    }
                }
            }
            let mut args = vec![
                "diff",
                "--numstat",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "-z",
            ];
            if staged {
                args.push("--cached");
            }
            args.push("--");
            if let Ok(raw) = self.git(&args) {
                stats.counts[usize::from(staged)] = raw
                    .split(|b| *b == 0)
                    .filter_map(|row| {
                        let mut fields = row.splitn(3, |b| *b == b'\t');
                        let added = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
                        let removed = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
                        Some((path_from_git(fields.next()?).ok()?, (added, removed)))
                    })
                    .collect();
            }
        }
        if let Some((local, remote)) = tracking {
            stats.tracking = self
                .tracking_for(&local.target, &remote.name, &remote.target)
                .ok();
        }
        stats
    }

    /// Recheck the local ref even when another client already fetched the tip.
    pub fn updated_tracking(
        &self,
        local: &Reference,
        known: Option<&str>,
    ) -> anyhow::Result<Option<Tracking>> {
        let Some(upstream) = local.upstream.as_deref() else {
            return Ok(None);
        };
        let Some(target) = self.optional_resolve(upstream, "commit")? else {
            return Ok(None);
        };
        if known == Some(target.as_str()) {
            return Ok(None);
        }
        self.tracking_for(&local.target, upstream, &target)
            .map(Some)
    }

    fn tracking_for(&self, local: &str, upstream: &str, target: &str) -> anyhow::Result<Tracking> {
        let (behind, ahead) = self.commit_counts(target, local)?;
        let mut unpushed = BTreeSet::new();
        // Only the timeline decoration is capped, never the branch count.
        if ahead > 0 {
            let range = format!("{target}..{local}");
            if let Ok(ids) = self.git(&["rev-list", "--max-count=1000", &range, "--"]) {
                unpushed = String::from_utf8_lossy(&ids)
                    .lines()
                    .map(str::to_owned)
                    .collect();
            }
        }
        Ok(Tracking {
            upstream: upstream.to_owned(),
            target: target.to_owned(),
            local_tip: local.to_owned(),
            behind,
            ahead,
            unpushed,
        })
    }

    /// Reject a stale sidebar before Git can include newly staged files.
    pub fn commit_reviewed(
        &self,
        message: &str,
        expected: &[u8],
        branch: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !message.trim().is_empty() && !expected.is_empty(),
            tr("提交说明或暂存区为空")
        );
        self.write(|| {
            let head = self.git(&["symbolic-ref", "--quiet", "HEAD"])?;
            anyhow::ensure!(
                String::from_utf8_lossy(&head).trim_end() == format!("refs/heads/{branch}")
                    && self.index_diff()? == expected,
                tr("分支或暂存区已变化，请刷新并重新核对")
            );
            self.git(&["commit", "-m", message])?;
            Ok(())
        })
    }
}

impl Change {
    /// Whole-file staging must not overwrite a partial hunk selection.
    pub fn whole_file(&self, staged: bool) -> bool {
        self.in_scope(staged)
            && !self.in_scope(!staged)
            && !self.conflicted()
            && self.original_path.is_none()
    }

    pub fn can_rollback(&self) -> bool {
        !self.conflicted() && self.original_path.is_none() && matches!(self.worktree, 'M' | 'D')
    }
}

impl Repository {
    /// Validate the filtered list again, then update the index in one Git command.
    pub fn toggle_files(&self, files: &[Change], staged: bool) -> anyhow::Result<()> {
        self.toggle_reviewed_files(files, staged, &BTreeMap::new())
    }

    /// Include saved conflict resolutions only when explicitly requested.
    /// Check every file before a single index update, including mixed selections.
    pub fn toggle_reviewed_files(
        &self,
        files: &[Change],
        staged: bool,
        resolutions: &BTreeMap<PathBuf, (ConflictVersions, String)>,
    ) -> anyhow::Result<()> {
        self.write(|| {
            anyhow::ensure!(!files.is_empty(), tr("没有可操作的文件"));
            let changes = self.status()?;
            let current: BTreeMap<_, _> = changes.iter().map(|c| (&c.path, c)).collect();
            let args = if !staged {
                &["add", "--"][..]
            } else if self.optional_resolve("HEAD", "commit")?.is_some() {
                &["restore", "--staged", "--"]
            } else {
                &["rm", "--cached", "--"]
            };
            let mut args = crate::os_args(args);
            for file in files {
                anyhow::ensure!(
                    current.get(&file.path) == Some(&file),
                    tr("文件状态已改变，请刷新后重试")
                );
                self.validate_worktree_path(&file.path)?;
                if file.conflicted() && !staged {
                    let (versions, text) = resolutions
                        .get(&file.path)
                        .ok_or_else(|| anyhow::anyhow!(tr("请先解决冲突")))?;
                    anyhow::ensure!(
                        self.conflict_versions(&file.path)? == *versions
                            && self.read_file(&file.path)? == text.as_bytes(),
                        tr("文件或索引已改变，请重新核对合并结果")
                    );
                } else {
                    anyhow::ensure!(
                        file.whole_file(staged),
                        tr("请单独核对部分暂存或重命名的文件")
                    );
                }
                args.push(file.path.as_os_str().to_owned());
            }
            self.run_os(&args, None, &[0])?;
            Ok(())
        })
    }
}

impl Snapshot {
    /// Compare local changes between snapshots, independent of remote tracking.
    /// A path may stay modified while its contents or staged blob change.
    pub fn same_local_changes(&self, other: &Self) -> bool {
        self.changes == other.changes
            && self.review.disk == other.review.disk
            && self.review.index == other.review.index
    }

    pub fn same_change(&self, other: &Self, path: &Path, staged: bool) -> bool {
        let find = |c: &&Change| c.path == path || c.original_path.as_deref() == Some(path);
        let Some(change) = self.changes.iter().find(find) else {
            return false;
        };
        change.in_scope(staged)
            && other.changes.iter().find(find) == Some(change)
            && self.same_change_metadata(other, change, path, staged)
    }

    /// Revalidate a parked selection in one pass over each status list.
    /// Match the actual path even if another file was renamed from it.
    pub fn same_selected_changes(&self, other: &Self, paths: &BTreeSet<PathBuf>) -> bool {
        let mut previous: BTreeMap<_, _> = other
            .changes
            .iter()
            .filter(|c| paths.contains(&c.path))
            .map(|c| (&c.path, c))
            .collect();
        if previous.len() != paths.len() {
            return false;
        }
        for change in &self.changes {
            let Some(old) = previous.remove(&change.path) else {
                continue;
            };
            if change != old
                || !self.same_change_metadata(other, change, &change.path, !change.in_scope(false))
            {
                return false;
            }
        }
        previous.is_empty()
    }

    fn same_change_metadata(
        &self,
        other: &Self,
        change: &Change,
        path: &Path,
        staged: bool,
    ) -> bool {
        self.review.lines(path, staged) == other.review.lines(path, staged)
            && (!change.in_scope(true)
                || self
                    .review
                    .index_entries
                    .get(path)
                    .is_some_and(|entry| other.review.index_entries.get(path) == Some(entry)))
            && (staged || self.review.disk.get(path) == other.review.disk.get(path))
    }
}

impl Repository {
    /// Commit the selected whole files. Git's path-limited commit preserves unrelated index entries.
    pub fn commit_selected(
        &self,
        message: &str,
        expected: &Snapshot,
        paths: &BTreeSet<PathBuf>,
    ) -> anyhow::Result<()> {
        use anyhow::ensure;
        ensure!(
            !paths.is_empty() && !message.trim().is_empty(),
            tr("请选择文件并填写提交说明")
        );
        self.write(|| {
            let current = self.snapshot()?;
            let branch = format!("refs/heads/{}", expected.branch);
            let tip = |snap: &Snapshot| {
                snap.refs
                    .iter()
                    .find(|r| r.name == branch)
                    .map(|r| r.target.clone())
            };
            ensure!(
                current.branch == expected.branch
                    && tip(&current) == tip(expected)
                    && String::from_utf8_lossy(&self.git(&["symbolic-ref", "--quiet", "HEAD"])?)
                        .trim_end()
                        == branch,
                tr("当前分支已变化，请刷新并重新核对")
            );
            ensure!(
                !current.changes.iter().any(Change::conflicted),
                tr("请先解决冲突")
            );
            let mut intent = crate::os_args(&["add", "--intent-to-add", "--"]);
            let mut args = crate::os_args(&["commit", "--only", "-m", message, "--"]);
            for path in paths {
                self.validate_worktree_path(path)?;
                let change = current
                    .changes
                    .iter()
                    .find(|c| &c.path == path)
                    .ok_or_else(|| anyhow::anyhow!(tr("文件已变化，请刷新并重新核对")))?;
                ensure!(
                    (change.whole_file(false) || change.whole_file(true))
                        && current.same_change(expected, path, change.in_scope(true)),
                    tf!(
                        "文件已变化或部分暂存，请重新核对 {}",
                        "File changed or partially staged. Review {}",
                        path.display()
                    )
                );
                if change.untracked() {
                    ensure!(
                        self.root().join(path).symlink_metadata()?.is_file(),
                        tr("新增文件仅支持普通文件")
                    );
                    intent.push(path.into());
                }
                args.push(path.into());
            }
            // --only needs to know new paths. Register only an intent, never their contents.
            let added = &intent[3..];
            if !added.is_empty() {
                self.run_os(&intent, None, &[0])?;
            }
            if let Err(e) = self.run_os(&args, None, &[0]) {
                if !added.is_empty() {
                    // A rejected hook must not leave the new files in the user's index.
                    let cleanup = self
                        .clone()
                        .with_cancellation(crate::CancellationToken::default());
                    let mut args = crate::os_args(&["rm", "--cached", "--"]);
                    for c in cleanup.status()? {
                        if (c.index, c.worktree) == (' ', 'A')
                            && added.contains(&c.path.as_os_str().to_owned())
                        {
                            args.push(c.path.into_os_string());
                        }
                    }
                    if args.len() > 3 {
                        cleanup.run_os(&args, None, &[0])?;
                    }
                }
                return Err(e);
            }
            Ok(())
        })
    }
}
