use crate::{Repository, path_args, path_from_git, records, validate_path};
use alula_platform::i18n::tr;
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};

const DIFF_OPTIONS: &[&str] = &[
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-renames",
    "--binary",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--unified=3",
    "--no-indent-heuristic",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HunkAction {
    Stage,
    Unstage,
    Rollback,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct PatchRange {
    pub old: std::ops::Range<usize>,
    pub new: std::ops::Range<usize>,
}

/// Parse the ASCII coordinates only. Patch bodies and paths need not be UTF-8.
/// The vector must correspond one-to-one with git apply's hunk ordinals.
pub fn patch_ranges(patch: &[u8]) -> Vec<PatchRange> {
    fn span(field: &str, sign: char) -> Option<std::ops::Range<usize>> {
        let coords = field.strip_prefix(sign)?;
        let (line, count) = coords.split_once(',').unwrap_or((coords, "1"));
        let line: usize = line.parse().ok()?;
        Some(line..line.checked_add(count.parse().ok()?)?)
    }
    hunk_offsets(patch)
        .into_iter()
        .map(|start| {
            let rest = &patch[start + 3..];
            let end = rest.windows(3).position(|x| x == b" @@")?;
            let (left, right) = std::str::from_utf8(&rest[..end]).ok()?.split_once(' ')?;
            Some(PatchRange {
                old: span(left, '-')?,
                new: span(right, '+')?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffTarget {
    Working,
    Staged,
    Between { old: String, new: String },
    Commit(String),
}

/// Reuse only the two immutable trees resolved for a particular file listing.
pub struct DiffTrees {
    target: DiffTarget,
    old: String,
    new: String,
}

impl DiffTrees {
    pub fn target(&self) -> &DiffTarget {
        &self.target
    }
}

#[derive(Clone, Debug)]
pub struct FileDiff {
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
    pub patch: Vec<u8>,
}

impl FileDiff {
    pub fn hunk_count(&self) -> usize {
        hunk_offsets(&self.patch).len()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConflictVersions {
    pub base: Option<Vec<u8>>,
    pub ours: Option<Vec<u8>>,
    pub theirs: Option<Vec<u8>>,
}

impl Repository {
    pub fn diff(&self, target: &DiffTarget, path: &Path) -> Result<FileDiff> {
        validate_path(path)?;
        let mut args = vec!["diff"];
        args.extend(DIFF_OPTIONS);
        // Pin symbolic revisions once, before starting independent reads.
        let head;
        let (old, new) = match target {
            DiffTarget::Working => {
                self.validate_worktree_path(path)?;
                (Some(""), None)
            }
            DiffTarget::Staged => {
                head = self.optional_resolve("HEAD", "tree")?;
                args.push("--cached");
                args.extend(head.as_deref());
                (head.as_deref(), Some(""))
            }
            DiffTarget::Between { .. } | DiffTarget::Commit(_) => {
                return self.diff_trees(&self.tree_pair(target)?, path);
            }
        };
        let mut diff = self.read_diff(path, args, old, new)?;
        // Ordinary git diff omits untracked files. Only this case needs
        // another patch, and ignored paths must remain excluded.
        if *target == DiffTarget::Working
            && diff.old.is_none()
            && diff.new.is_some()
            && self.is_untracked(path)?
        {
            let mut args = vec!["diff"];
            args.extend(DIFF_OPTIONS);
            args.extend(["--no-index", "--", "/dev/null"]);
            diff.patch = self.run_os(&path_args(&args, path), None, &[0, 1])?.stdout;
        }
        Ok(diff)
    }

    // An empty prefix denotes the index. A missing left tree is an unborn
    // HEAD, and a missing right tree reads the working file directly.
    fn read_diff(
        &self,
        path: &Path,
        mut args: Vec<&str>,
        old: Option<&str>,
        new: Option<&str>,
    ) -> Result<FileDiff> {
        args.push("--");
        std::thread::scope(|scope| {
            let patch = scope.spawn(|| self.git_path(&args, path));
            let before = scope.spawn(|| match old {
                Some(tree) => self.object_content(tree, path),
                None => Ok(None),
            });
            let new = match new {
                Some(tree) => self.object_content(tree, path)?,
                None => self.working_content(path)?,
            };
            Ok(FileDiff {
                old: before.join().expect("Git blob reader panicked")?,
                new,
                patch: patch.join().expect("Git patch reader panicked")?,
            })
        })
    }

    pub fn changed_files(&self, target: &DiffTarget) -> Result<Vec<PathBuf>> {
        match target {
            DiffTarget::Working | DiffTarget::Staged => {
                let mut paths = std::collections::BTreeSet::new();
                for change in self.status()? {
                    let status = if *target == DiffTarget::Working {
                        change.worktree
                    } else {
                        change.index
                    };
                    if status != ' ' && (*target == DiffTarget::Working || !change.untracked()) {
                        paths.insert(change.path);
                        if status == 'R' {
                            paths.extend(change.original_path);
                        }
                    }
                }
                Ok(paths.into_iter().collect())
            }
            DiffTarget::Between { .. } | DiffTarget::Commit(_) => {
                self.list_diff_trees(target).map(|(_, paths)| paths)
            }
        }
    }

    pub fn conflict_versions(&self, path: &Path) -> Result<ConflictVersions> {
        Ok(ConflictVersions {
            base: self.object_content(":1", path)?,
            ours: self.object_content(":2", path)?,
            theirs: self.object_content(":3", path)?,
        })
    }

    pub fn stage_hunk(&self, path: &Path, hunk: usize) -> Result<()> {
        self.apply_hunks(path, &[hunk], HunkAction::Stage, None)
    }

    pub fn unstage_hunk(&self, path: &Path, hunk: usize) -> Result<()> {
        self.apply_hunks(path, &[hunk], HunkAction::Unstage, None)
    }

    pub fn stage_hunk_checked(
        &self,
        path: &Path,
        hunk: usize,
        expected_patch: &[u8],
    ) -> Result<()> {
        self.apply_hunks(path, &[hunk], HunkAction::Stage, Some(expected_patch))
    }

    pub fn unstage_hunk_checked(
        &self,
        path: &Path,
        hunk: usize,
        expected_patch: &[u8],
    ) -> Result<()> {
        self.apply_hunks(path, &[hunk], HunkAction::Unstage, Some(expected_patch))
    }

    pub fn apply_hunks_checked(
        &self,
        path: &Path,
        hunks: &[usize],
        action: HunkAction,
        expected_patch: &[u8],
    ) -> Result<()> {
        self.apply_hunks(path, hunks, action, Some(expected_patch))
    }

    fn apply_hunks(
        &self,
        path: &Path,
        hunks: &[usize],
        action: HunkAction,
        expected_patch: Option<&[u8]>,
    ) -> Result<()> {
        self.write(|| {
            self.validate_worktree_path(path)?;
            let target = if action == HunkAction::Unstage {
                DiffTarget::Staged
            } else {
                DiffTarget::Working
            };
            let diff = self.diff(&target, path)?;
            ensure!(
                expected_patch.is_none_or(|expected| expected == diff.patch),
                "Diff changed. Refresh it before applying this hunk."
            );
            let offsets = hunk_offsets(&diff.patch);
            let selected: std::collections::BTreeSet<_> = hunks.iter().copied().collect();
            ensure!(
                !selected.is_empty()
                    && selected.len() == hunks.len()
                    && selected.iter().all(|i| *i < offsets.len()),
                tr("请选择有效且不重复的改动块")
            );
            ensure!(
                diff.patch.starts_with(b"diff --git ")
                    && diff
                        .patch
                        .split(|b| *b == b'\n')
                        .filter(|line| line.starts_with(b"diff --git "))
                        .count()
                        == 1,
                tr("仅支持单文件文本补丁")
            );
            if action == HunkAction::Rollback {
                ensure!(
                    diff.old.is_some()
                        && diff.new.is_some()
                        && self.root().join(path).symlink_metadata()?.is_file()
                        && self.status()?.iter().any(|change| change.path == path
                            && change.worktree == 'M'
                            && !change.conflicted()),
                    tr("仅允许回滚已跟踪的普通文件修改")
                );
            }
            let header = &diff.patch[..offsets[0]];
            let mut patch = Vec::new();
            for line in header.split_inclusive(|&byte| byte == b'\n') {
                // Keep file creation/deletion metadata only when the patch represents the entire change.
                if line.starts_with(b"index ")
                    || line.starts_with(b"old mode ")
                    || line.starts_with(b"new mode ")
                {
                    continue;
                }
                patch.extend_from_slice(line);
            }
            // Submit the complete selection once. Git does its own context checks
            // and refuses the whole patch if a hunk cannot be applied.
            for index in selected {
                let end = offsets.get(index + 1).copied().unwrap_or(diff.patch.len());
                patch.extend_from_slice(&diff.patch[offsets[index]..end]);
            }
            let mut args = vec!["apply", "--whitespace=nowarn"];
            if action != HunkAction::Rollback {
                args.push("--cached");
            }
            if action != HunkAction::Stage {
                args.push("--reverse");
            }
            args.push("-");
            self.run(&args, Some(&patch), &[0])?;
            Ok(())
        })
    }

    pub fn stash_files(&self, id: &str) -> Result<Vec<PathBuf>> {
        let stash = self.stash_entry(id)?.id;
        let base = format!("{stash}^1");
        let mut paths = self.tree_changed_files(&base, &stash)?;
        // --index can restore a staged change even when the working copy
        // was edited back to HEAD before stashing.
        paths.extend(self.tree_changed_files(&base, &format!("{stash}^2"))?);
        if let Some(untracked) = self.optional_resolve(&format!("{stash}^3"), "tree")? {
            paths.extend(self.tree_changed_files(&self.empty_tree()?, &untracked)?);
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    pub fn stash_target(&self, id: &str, path: &Path) -> Result<DiffTarget> {
        validate_path(path)?;
        let id = self.stash_entry(id)?.id;
        if let Some(extra) = self.optional_resolve(&format!("{id}^3"), "commit")?
            && self.object_content(&extra, path)?.is_some()
        {
            return Ok(DiffTarget::Commit(extra));
        }
        let base = format!("{id}^1");
        let changes = self.git_path(
            &[
                "diff",
                "--no-ext-diff",
                "--no-renames",
                "--name-only",
                "-z",
                &base,
                &id,
                "--",
            ],
            path,
        )?;
        if changes.is_empty() {
            return Ok(DiffTarget::Between {
                old: base,
                new: format!("{id}^2"),
            });
        }
        Ok(DiffTarget::Commit(id))
    }
    pub fn stash_preview(&self, id: &str, path: &Path) -> Result<FileDiff> {
        self.diff(&self.stash_target(id, path)?, path)
    }

    pub fn list_diff_trees(&self, target: &DiffTarget) -> Result<(DiffTrees, Vec<PathBuf>)> {
        let trees = self.tree_pair(target)?;
        let paths = self.tree_changed_files(&trees.old, &trees.new)?;
        Ok((trees, paths))
    }

    pub fn diff_trees(&self, trees: &DiffTrees, path: &Path) -> Result<FileDiff> {
        validate_path(path)?;
        let mut args = vec!["diff"];
        args.extend(DIFF_OPTIONS);
        args.extend([trees.old.as_str(), trees.new.as_str()]);
        self.read_diff(path, args, Some(&trees.old), Some(&trees.new))
    }

    fn tree_pair(&self, target: &DiffTarget) -> Result<DiffTrees> {
        let (old, new) = match target {
            DiffTarget::Between { old, new } => {
                (self.resolve(old, "tree")?, self.resolve(new, "tree")?)
            }
            DiffTarget::Commit(revision) => {
                let commit = self.resolve(revision, "commit")?;
                let parent = match self.optional_resolve(&format!("{commit}^1"), "tree")? {
                    Some(parent) => parent,
                    None => self.empty_tree()?,
                };
                (parent, self.resolve(&commit, "tree")?)
            }
            _ => anyhow::bail!("Expected a commit or tree comparison"),
        };
        Ok(DiffTrees {
            target: target.clone(),
            old,
            new,
        })
    }

    fn tree_changed_files(&self, old: &str, new: &str) -> Result<Vec<PathBuf>> {
        let output = self.git(&[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            old,
            new,
            "--",
        ])?;
        records(&output).into_iter().map(path_from_git).collect()
    }

    fn empty_tree(&self) -> Result<String> {
        let output = self.run(&["hash-object", "-t", "tree", "--stdin"], Some(&[]), &[0])?;
        Ok(String::from_utf8(output)?.trim().to_owned())
    }

    fn is_untracked(&self, path: &Path) -> Result<bool> {
        Ok(!self
            .git_path(
                &["ls-files", "--others", "--exclude-standard", "-z", "--"],
                path,
            )?
            .is_empty())
    }
}

fn hunk_offsets(patch: &[u8]) -> Vec<usize> {
    let mut offset = 0;
    let mut offsets = Vec::new();
    for line in patch.split_inclusive(|&byte| byte == b'\n') {
        if line.starts_with(b"@@ ") {
            offsets.push(offset);
        }
        offset += line.len();
    }
    offsets
}

/// A worktree-only restore is valid for exactly the paths and diff reviewed.
#[derive(PartialEq, Eq)]
pub struct Rollback {
    root: PathBuf,
    paths: Vec<PathBuf>,
    patch: Vec<u8>,
}

impl Repository {
    pub fn review_rollback(&self, paths: &[PathBuf]) -> Result<Rollback> {
        ensure!(!paths.is_empty(), tr("没有可回滚的文件"));
        let changes = self.status()?;
        let eligible: std::collections::BTreeSet<_> = changes
            .iter()
            .filter(|c| c.can_rollback())
            .map(|c| &c.path)
            .collect();
        let mut args = crate::os_args(&["diff"]);
        args.extend(DIFF_OPTIONS.iter().map(std::ffi::OsString::from));
        args.push("--".into());
        for path in paths {
            self.validate_worktree_path(path)?;
            ensure!(
                eligible.contains(path),
                tr("仅可回滚已跟踪文件的未暂存修改或删除，请刷新")
            );
            match self.root().join(path).symlink_metadata() {
                Ok(m) => ensure!(m.is_file(), tr("仅支持普通文件")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            args.push(path.into());
        }
        let patch = self.run_os(&args, None, &[0])?.stdout;
        ensure!(!patch.is_empty(), tr("文件已改变，请刷新"));
        Ok(Rollback {
            root: self.root().to_owned(),
            paths: paths.to_owned(),
            patch,
        })
    }

    pub fn rollback_reviewed(&self, reviewed: Rollback) -> Result<()> {
        self.write(|| {
            ensure!(
                self.review_rollback(&reviewed.paths)? == reviewed,
                tr("文件已改变，请重新检查差异")
            );
            let mut args = crate::os_args(&["restore", "--worktree", "--"]);
            args.extend(reviewed.paths.into_iter().map(PathBuf::into_os_string));
            self.run_os(&args, None, &[0])?;
            Ok(())
        })
    }
}
