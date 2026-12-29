use alula_platform::fs::{FileOrLink, open_file_or_link};
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context, Result, ensure};
use std::{
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
};

const LIMIT: u64 = 64 * 1024 * 1024;

pub fn read(root: &Path, path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match open_file_or_link(root, path) {
        Ok(FileOrLink::File(file)) => file,
        Ok(FileOrLink::Link(name)) => return Ok(Some(name)),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("Could not open worktree file"),
    };
    ensure!(
        file.metadata()?.len() <= LIMIT,
        "File exceeds the read limit"
    );
    let mut content = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut content)?;
    ensure!(content.len() as u64 <= LIMIT, "File exceeds the read limit");
    Ok(Some(content))
}

/// Resolve against the open checkout, never the process directory. Collapse
/// leading parents of the canonical root only. Later components may be links.
pub fn worktree_target(root: &Path, input: &Path) -> Result<PathBuf> {
    ensure!(!input.as_os_str().is_empty(), tr("请输入目标路径"));
    if input.is_absolute() {
        return Ok(input.to_owned());
    }
    let mut target = root.to_owned();
    let mut parts = input.components();
    loop {
        match parts.clone().next() {
            Some(Component::CurDir) => {}
            Some(Component::ParentDir) => {
                target.pop();
            }
            _ => break,
        }
        parts.next();
    }
    target.push(parts.as_path());
    ensure!(target.is_absolute(), tr("无法确定工作树的完整路径"));
    Ok(target)
}

#[derive(Debug)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub relation: Relation,
    pub changes: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Relation {
    Equal(String),
    Merged(String),
    Unknown,
}

impl crate::Repository {
    pub fn worktrees(&self) -> Result<Vec<PathBuf>> {
        Ok(self
            .worktree_entries()?
            .into_iter()
            .map(|t| t.path)
            .collect())
    }

    /// A checkout directory can have any name. Read all identities from
    /// the same NUL-delimited snapshot, including detached HEADs.
    pub fn worktree_entries(&self) -> Result<Vec<Worktree>> {
        let output = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        let mut trees = Vec::new();
        let mut fields = output.split(|b| *b == 0);
        while let Some(field) = fields.next() {
            let Some(path) = field.strip_prefix(b"worktree ") else {
                continue;
            };
            let mut tree = Worktree {
                path: crate::path_from_git(path)?,
                branch: None,
                head: None,
                relation: Relation::Unknown,
                changes: None,
            };
            for field in fields.by_ref().take_while(|f| !f.is_empty()) {
                if let Some(branch) = field.strip_prefix(b"branch refs/heads/") {
                    tree.branch = Some(String::from_utf8_lossy(branch).into_owned());
                } else if let Some(head) = field.strip_prefix(b"HEAD ") {
                    tree.head = Some(String::from_utf8_lossy(head).into_owned());
                }
            }
            trees.push(tree);
        }
        Ok(trees)
    }

    /// Only the worktree menu needs per-checkout status. Keep path discovery
    /// and removal validation independent of potentially slow status scans.
    pub fn worktree_report(&self) -> Result<(Vec<Worktree>, Vec<crate::Reference>)> {
        let mut trees = self.worktree_entries()?;
        let origin = self
            .git(&["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"])
            .ok()
            .and_then(|v| String::from_utf8(v).ok());
        let default = origin
            .as_deref()
            .and_then(|v| v.trim().strip_prefix("refs/remotes/origin/"));
        let refs = self.references().unwrap_or_default();
        let base = [
            Some("main"),
            default,
            Some("master"),
            trees.first().and_then(|t| t.branch.as_deref()),
        ]
        .into_iter()
        .flatten()
        .find_map(|name| {
            let local = format!("refs/heads/{name}");
            refs.iter()
                .find(|r| r.name == local)
                .map(|r| (name.to_owned(), &r.target))
        });
        for tree in &mut trees {
            if let (Some((name, tip)), Some(head)) = (&base, &tree.head) {
                tree.relation = if head == *tip {
                    Relation::Equal(name.clone())
                } else if self
                    .git(&[
                        "--no-replace-objects",
                        "merge-base",
                        "--is-ancestor",
                        head,
                        tip,
                    ])
                    .is_ok()
                {
                    Relation::Merged(name.clone())
                } else {
                    Relation::Unknown
                };
            }
            tree.changes =
                Self::open_with_options(&tree.path, Some(self.git.clone()), self.token.clone())
                    .ok()
                    .filter(|r| {
                        r.root == tree.path && std::sync::Arc::ptr_eq(&self.writes, &r.writes)
                    })
                    .and_then(|r| r.status().ok())
                    .map(|v| v.len());
        }
        Ok((trees, refs))
    }

    /// None checks out an existing local branch. A base creates a new branch,
    /// never resetting an existing ref or implicitly guessing a remote.
    pub fn create_worktree(&self, path: &Path, branch: &str, base: Option<&str>) -> Result<()> {
        let path = worktree_target(self.root(), path)?;
        ensure!(!branch.is_empty(), tr("请输入或选择本地分支"));
        ensure!(base != Some(""), tr("请输入或选择起点"));
        self.check_branch_name(branch)
            .context(tr("本地分支名无效"))?;
        self.write(|| {
            ensure!(!path.try_exists()?, tr("目标目录已存在，请选择新路径"));
            let local = format!("refs/heads/{branch}");
            let existing = self.optional_resolve(&local, "commit")?.is_some();
            let mut args = crate::os_args(&["worktree", "add"]);
            let start = if let Some(base) = base {
                ensure!(!existing, tr("本地分支已存在，请切换到已有分支"));
                args.extend(crate::os_args(&["-b", branch]));
                self.resolve(base, "commit")
                    .context(tr("起点不是有效提交或引用"))?
            } else {
                ensure!(existing, tr("未找到已有本地分支"));
                ensure!(
                    self.branch_worktree(&local)?.is_none(),
                    tr("该分支已在工作树中检出")
                );
                branch.to_owned()
            };
            args.push("--".into());
            args.push(path.into());
            args.push(start.into());
            self.run_os(&args, None, &[0])?;
            Ok(())
        })
    }

    /// Revalidate the registered root after confirmation. Git remains the
    /// final authority on locks, submodules and changes made during removal.
    pub fn remove_worktree(&self, path: &Path) -> Result<()> {
        self.write(|| {
            let trees = self.worktrees()?;
            ensure!(
                trees.iter().skip(1).any(|p| p == path),
                tr("不能删除主工作树或未登记的路径")
            );
            let root = path.canonicalize().context(tr("工作树目录已失效"))?;
            ensure!(
                root == path && root != self.root,
                tr("不能删除当前工作树或替换后的路径")
            );
            let linked =
                Self::open_with_options(&root, Some(self.git.clone()), self.token.clone())?;
            ensure!(
                linked.root == root && std::sync::Arc::ptr_eq(&self.writes, &linked.writes),
                tr("工作树不属于当前仓库")
            );
            ensure!(
                linked
                    .git(&[
                        "status",
                        "--porcelain",
                        "--untracked-files=normal",
                        "--ignored"
                    ])?
                    .is_empty(),
                tr("工作树含改动、未跟踪或被忽略的文件，请先处理")
            );
            self.git_path(&["worktree", "remove", "--"], path)
                .map_err(|e| {
                    anyhow::anyhow!(tf!(
                        "移除失败，请检查工作树锁定状态和本地改动 · {e}",
                        "Removal failed. Check worktree lock and local changes · {e}"
                    ))
                })?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn working_file_distinguishes_absent_invalid_and_oversized_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let content = b"\0raw\xff";
        fs::write(root.join("data"), content).unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        assert_eq!(read(root, Path::new("data")).unwrap().unwrap(), content);
        for missing in ["missing", "sub/missing", "gone/data"] {
            assert_eq!(read(root, Path::new(missing)).unwrap(), None);
        }
        for invalid in ["sub", "data/", "sub/../data"] {
            assert!(read(root, Path::new(invalid)).is_err(), "{invalid}");
        }
        fs::File::create(root.join("large"))
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        let error = read(root, Path::new("large")).unwrap_err();
        assert!(error.to_string().contains("read limit"));
    }

    #[cfg(unix)]
    #[test]
    fn links_preserve_raw_target_names_even_when_dangling() {
        use std::{
            ffi::OsStr,
            os::unix::{ffi::OsStrExt, fs::symlink},
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = Path::new("link");
        let target = b"missing-\xfe";
        symlink(OsStr::from_bytes(target), root.join(path)).unwrap();
        assert_eq!(read(root, path).unwrap().unwrap(), target);
        assert!(alula_platform::fs::open_file(root, path).is_err());
    }
}
