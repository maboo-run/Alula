use super::{
    Commit, Comparison, DiffTarget, Repository,
    history::{LOG_FORMAT, parse_log},
};
use alula_platform::i18n::tr;
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Push,
    Pull,
}

/// A single branch transfer pinned to immutable commits. The remote
/// URL is used only for revalidation. It may contain credentials, never log it.
#[derive(Clone, Eq, PartialEq)]
pub struct BranchReview {
    pub branch: String,
    pub remote: String,
    pub destination: String,
    pub comparison: Comparison,
    pub direction: Direction,
    pub overlaps: Vec<PathBuf>,
    pub local_changes: usize,
    endpoint: Vec<u8>,
}

impl BranchReview {
    pub fn count(&self) -> usize {
        match self.direction {
            Direction::Push => self.comparison.ahead,
            Direction::Pull => self.comparison.behind,
        }
    }
    pub fn target(&self) -> DiffTarget {
        let c = &self.comparison;
        let base = c.merge_base.as_ref();
        let (old, new) = match self.direction {
            Direction::Push => (base.unwrap_or(&c.old), &c.new),
            Direction::Pull => (base.unwrap_or(&c.new), &c.old),
        };
        DiffTarget::Between {
            old: old.clone(),
            new: new.clone(),
        }
    }
    pub fn can_apply(&self) -> bool {
        self.count() > 0
            && self.overlaps.is_empty()
            && match self.direction {
                Direction::Push => self.comparison.behind == 0,
                Direction::Pull => self.comparison.ahead == 0,
            }
    }
}

#[derive(PartialEq, Eq)]
struct Upstream {
    branch: String,
    remote: String,
    destination: String,
    tracking: String,
}

impl Repository {
    pub fn review_push(&self) -> Result<BranchReview> {
        self.branch_review(Direction::Push)
    }
    pub fn review_pull(&self) -> Result<BranchReview> {
        self.branch_review(Direction::Pull)
    }
    fn current_upstream(&self) -> Result<Option<Upstream>> {
        let name =
            String::from_utf8(self.run(&["symbolic-ref", "--quiet", "HEAD"], None, &[0, 1])?)?;
        let branch = name.trim_end();
        if !branch.starts_with("refs/heads/") {
            return Ok(None);
        }
        let bytes = self.git(&[
            "for-each-ref",
            "--format=%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)",
            branch,
        ])?;
        let fields: Vec<_> = std::str::from_utf8(&bytes)?
            .trim_end_matches('\n')
            .split('\0')
            .collect();
        let [local, remote, destination, tracking] = fields.as_slice() else {
            return Ok(None);
        };
        if *local != branch
            || remote.is_empty()
            || *remote == "."
            || !destination.starts_with("refs/heads/")
            || !tracking.starts_with("refs/remotes/")
        {
            return Ok(None);
        }
        Ok(Some(Upstream {
            branch: branch.to_owned(),
            remote: (*remote).to_owned(),
            destination: (*destination).to_owned(),
            tracking: (*tracking).to_owned(),
        }))
    }

    /// Compare the advertised tip to the remote-tracking ref, never to HEAD.
    /// Return true only after fetching that branch. Leave manual FETCH_HEAD,
    /// tags, other branches, submodules and the working tree alone.
    pub fn fetch_if_upstream_changed(&self) -> Result<bool> {
        let Some(upstream) = self.current_upstream()? else {
            return Ok(false);
        };
        let before = self.optional_resolve(&upstream.tracking, "commit")?;
        let advertised = self.git(&[
            "ls-remote",
            "--heads",
            "--",
            &upstream.remote,
            &upstream.destination,
        ])?;
        let tip = std::str::from_utf8(&advertised)?
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(_, name)| *name == upstream.destination)
            .map(|(id, _)| id)
            .context(tr("远端没有返回当前上游分支，请检查分支和访问权限"))?;
        ensure!(
            matches!(tip.len(), 40 | 64) && tip.bytes().all(|b| b.is_ascii_hexdigit()),
            tr("远端返回的提交 ID 无效")
        );
        if before.as_deref() == Some(tip) {
            return Ok(false);
        }

        // The network probe runs outside the write lock. A foreground branch
        // switch or fetch while it was in flight supersedes this result.
        self.write(|| {
            if self.current_upstream()?.as_ref() != Some(&upstream)
                || self.optional_resolve(&upstream.tracking, "commit")? != before
            {
                return Ok(false);
            }
            let spec = format!("+{}:{}", upstream.destination, upstream.tracking);
            self.git(&[
                "fetch",
                "--no-tags",
                "--no-prune",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--refmap=",
                "--",
                &upstream.remote,
                &spec,
            ])?;
            Ok(true)
        })
    }

    fn branch_review(&self, direction: Direction) -> Result<BranchReview> {
        let upstream = self
            .current_upstream()?
            .context(tr("请先检出本地分支并设置远端跟踪分支"))?;
        let remote = upstream.remote.as_str();
        let endpoint = match direction {
            Direction::Push => self.git(&["remote", "get-url", "--push", "--all", "--", remote])?,
            Direction::Pull => self.git(&["remote", "get-url", "--all", "--", remote])?,
        };
        ensure!(
            endpoint
                .strip_suffix(b"\n")
                .is_some_and(|url| !url.is_empty() && !url.contains(&b'\n')),
            tr("请为此远端配置唯一地址")
        );
        let comparison = self
            .compare(&upstream.tracking, &upstream.branch)
            .context(tr("无法读取远端跟踪分支，请先 Fetch"))?;
        let mut plan = BranchReview {
            direction,
            local_changes: 0,
            overlaps: vec![],
            branch: upstream.branch,
            remote: upstream.remote,
            destination: upstream.destination,
            comparison,
            endpoint,
        };
        if direction == Direction::Pull {
            let local = self.status()?;
            plan.local_changes = local.len();
            let incoming = if plan.count() == 0 {
                vec![]
            } else {
                self.changed_files(&plan.target())?
            };
            for change in local {
                if change.conflicted()
                    || std::iter::once(&change.path)
                        .chain(change.original_path.iter())
                        .any(|path| {
                            incoming
                                .iter()
                                .any(|other| path.starts_with(other) || other.starts_with(path))
                        })
                {
                    plan.overlaps.push(change.path);
                }
            }
        }
        Ok(plan)
    }

    pub fn transfer_history(
        &self,
        plan: &BranchReview,
        skip: usize,
        limit: usize,
    ) -> Result<Vec<Commit>> {
        let c = &plan.comparison;
        let range = match plan.direction {
            Direction::Push => format!("{}..{}", c.old, c.new),
            Direction::Pull => format!("{}..{}", c.new, c.old),
        };
        let output = self.git(&[
            "log",
            "-z",
            LOG_FORMAT,
            &format!("--skip={skip}"),
            &format!("--max-count={}", limit.min(1000)),
            &range,
            "--",
        ])?;
        parse_log(&output)
    }
    pub fn pull_reviewed(&self, expected: &BranchReview) -> Result<()> {
        self.write(|| {
            let current = self.review_pull()?;
            ensure!(
                current == *expected,
                tr("本地状态或上游已变化，请刷新后重新审阅")
            );
            ensure!(
                current.can_apply(),
                tr("无法快进，请先处理分叉或重叠的文件")
            );
            // Only the inspected object can be integrated. A second git pull
            // would fetch again and could silently accept a different tip.
            self.git(&[
                "merge",
                "--ff-only",
                "--no-autostash",
                "--no-edit",
                &current.comparison.old,
            ])?;
            Ok(())
        })
    }
    pub fn push_reviewed(&self, expected: &BranchReview) -> Result<()> {
        self.write(|| {
            let current = self.review_push()?;
            ensure!(
                current == *expected,
                tr("分支、提交或推送目标已变化，请重新审阅")
            );
            ensure!(
                current.comparison.ahead > 0 && current.comparison.behind == 0,
                tr("没有可直接推送的提交，请检查上游状态")
            );
            self.push_plan(&current)
        })
    }
    pub fn push(&self) -> Result<()> {
        self.write(|| self.push_plan(&self.review_push()?))
    }
    fn push_plan(&self, plan: &BranchReview) -> Result<()> {
        let spec = format!("{}:{}", plan.comparison.new, plan.destination);
        self.git(&[
            "push",
            "--no-mirror",
            "--no-follow-tags",
            "--no-force",
            "--no-force-with-lease",
            "--",
            &plan.remote,
            &spec,
        ])?;
        Ok(())
    }
}
