use alula_platform::i18n::tr;
use alula_platform::tf;
mod diff;
mod history;
mod sidebar;
pub use sidebar::{ReviewStats, Tracking};
mod transfer;
pub use transfer::{BranchReview, Direction};
mod process;
mod worktree;
pub use worktree::{Relation as WorktreeRelation, Worktree, worktree_target};

pub use diff::{
    ConflictVersions, DiffTarget, DiffTrees, FileDiff, HunkAction, PatchRange, Rollback,
    patch_ranges,
};
pub use history::{BlameLine, Commit, Comparison, HistoryScope};
pub use process::CancellationToken;

use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};

#[derive(Clone, Debug)]
pub struct Repository {
    root: PathBuf,
    git: PathBuf,
    token: CancellationToken,
    timeout: Duration,
    writes: Arc<Mutex<()>>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub branch: String,
    pub changes: Vec<Change>,
    pub refs: Vec<Reference>,
    pub stashes: Vec<Stash>,
    pub review: ReviewStats,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub original_path: Option<PathBuf>,
    pub index: char,
    pub worktree: char,
}

impl Change {
    pub fn untracked(&self) -> bool {
        self.index == '?' && self.worktree == '?'
    }

    pub fn in_scope(&self, staged: bool) -> bool {
        if self.conflicted() {
            return !staged;
        }
        if staged {
            self.index != ' ' && self.index != '?'
        } else {
            self.worktree != ' ' || self.untracked()
        }
    }
    pub fn conflicted(&self) -> bool {
        matches!(
            (self.index, self.worktree),
            ('U', _) | (_, 'U') | ('D', 'D') | ('A', 'A')
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug)]
pub struct Reference {
    pub name: String,
    pub kind: RefKind,
    pub target: String,
    pub upstream: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Stash {
    pub id: String,
    pub selector: String,
    pub date: String,
    pub message: String,
}

type WriteLocks = Vec<(PathBuf, Weak<Mutex<()>>)>;

fn repository_lock(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<WriteLocks>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    locks.retain(|(_, lock)| lock.strong_count() > 0);
    if let Some(lock) = locks
        .iter()
        .find(|(root, _)| root == path)
        .and_then(|(_, lock)| lock.upgrade())
    {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.push((path.to_owned(), Arc::downgrade(&lock)));
    lock
}

impl Repository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_options(path, None, CancellationToken::default())
    }

    pub fn open_with_git(path: impl AsRef<Path>, git: impl Into<PathBuf>) -> Result<Self> {
        Self::open_with_options(path, Some(git.into()), CancellationToken::default())
    }

    pub fn open_with_options(
        path: impl AsRef<Path>,
        git: Option<PathBuf>,
        token: CancellationToken,
    ) -> Result<Self> {
        let mut repo = Self::discover(path.as_ref(), git, token)?;
        let common = repo.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let common = path_from_git(common.strip_suffix(b"\n").unwrap_or(&common))?;
        repo.writes = repository_lock(&fs::canonicalize(common)?);
        Ok(repo)
    }

    /// One-shot inventory for search and indexing. These reads don't need the
    /// common Git directory used to serialize writes across linked worktrees.
    pub fn files_at(
        path: &Path,
        git: Option<PathBuf>,
        token: CancellationToken,
    ) -> Result<Vec<PathBuf>> {
        Self::discover(path, git, token)?.files()
    }

    // Keep this private. Only open_with_options may return a writable handle.
    fn discover(path: &Path, git: Option<PathBuf>, token: CancellationToken) -> Result<Self> {
        let git = git
            .or_else(|| std::env::var_os("ALULA_GIT").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("git"));
        let mut repo = Self {
            root: fs::canonicalize(path).context("Could not open repository directory")?,
            git,
            token,
            timeout: Duration::from_secs(60),
            writes: Arc::new(Mutex::new(())),
        };
        let root = repo.git(&["rev-parse", "--show-toplevel"])?;
        repo.root = fs::canonicalize(path_from_git(root.strip_suffix(b"\n").unwrap_or(&root))?)?;
        Ok(repo)
    }

    pub fn git_executable(&self) -> &Path {
        &self.git
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn with_cancellation(mut self, token: CancellationToken) -> Self {
        self.token = token;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn git_version(&self) -> Result<String> {
        Ok(display(self.git(&["--version"])?).trim().to_owned())
    }

    fn current_ref(&self) -> Result<String> {
        let branch = self.run(&["symbolic-ref", "--quiet", "HEAD"], None, &[0, 1])?;
        let branch = if branch.is_empty() {
            display(self.git(&["rev-parse", "--short", "HEAD"])?)
        } else {
            display(branch)
        };
        Ok(branch.trim_end().to_owned())
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        let branch = self.current_ref()?;
        let branch = branch.as_str();
        let changes = self.status()?;
        let refs = self.references()?;
        let tracking = refs.iter().find(|r| r.name == branch).and_then(|local| {
            let upstream = local.upstream.as_deref()?;
            let remote = refs
                .iter()
                .find(|r| r.kind == RefKind::Remote && r.name == upstream)?;
            Some((local, remote))
        });
        Ok(Snapshot {
            branch: branch
                .strip_prefix("refs/heads/")
                .unwrap_or(branch)
                .to_owned(),
            review: self.review_stats(&changes, tracking),
            changes,
            refs,
            stashes: self.stashes()?,
        })
    }

    pub fn status(&self) -> Result<Vec<Change>> {
        let output = self.git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        let mut records = output
            .split(|&byte| byte == 0)
            .filter(|record| !record.is_empty());
        let mut changes = Vec::new();
        while let Some(record) = records.next() {
            ensure!(
                record.len() > 3 && record[2] == b' ',
                "Invalid Git status record"
            );
            let index = record[0] as char;
            let worktree = record[1] as char;
            let original_path = if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
                Some(path_from_git(
                    records.next().context("Missing original Git path")?,
                )?)
            } else {
                None
            };
            changes.push(Change {
                path: path_from_git(&record[3..])?,
                original_path,
                index,
                worktree,
            });
        }
        Ok(changes)
    }

    pub fn references(&self) -> Result<Vec<Reference>> {
        self.list_references(None)
    }

    /// Branch tips that can reach this commit, including remote tracking branches.
    pub fn branches_containing(&self, revision: &str) -> Result<Vec<Reference>> {
        let id = self.resolve(revision, "commit")?;
        self.list_references(Some(&id))
    }

    fn list_references(&self, contains: Option<&str>) -> Result<Vec<Reference>> {
        let mut args = vec![
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(upstream)%00%(symref)",
        ];
        if let Some(id) = contains {
            args.extend(["--contains", id]);
        }
        args.extend(["refs/heads", "refs/remotes"]);
        if contains.is_none() {
            args.push("refs/tags");
        }
        let output = self.git(&args)?;
        output
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .filter_map(|line| {
                let fields: Vec<_> = line.split(|&byte| byte == 0).collect();
                if fields.len() != 4 {
                    return Some(Err(anyhow::anyhow!("Invalid Git reference record")));
                }
                if !fields[3].is_empty() {
                    return None;
                }
                let name = display(fields[0].to_vec());
                let kind = if name.starts_with("refs/heads/") {
                    RefKind::Local
                } else if name.starts_with("refs/remotes/") {
                    RefKind::Remote
                } else {
                    RefKind::Tag
                };
                Some(Ok(Reference {
                    name,
                    kind,
                    target: display(fields[1].to_vec()),
                    upstream: (!fields[2].is_empty()).then(|| display(fields[2].to_vec())),
                }))
            })
            .collect()
    }

    pub fn stashes(&self) -> Result<Vec<Stash>> {
        let output = self.git(&["stash", "list", "-z", "--format=%H%x00%gd%x00%gs%x00%cI"])?;
        let fields = records(&output);
        fields
            .chunks(4)
            .map(|pair| {
                ensure!(pair.len() == 4, "Invalid Git stash record");
                Ok(Stash {
                    id: display(pair[0].to_vec()),
                    selector: display(pair[1].to_vec()),
                    message: display(pair[2].to_vec()),
                    date: display(pair[3].to_vec()),
                })
            })
            .collect()
    }

    pub fn files(&self) -> Result<Vec<PathBuf>> {
        let output = self.git(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])?;
        let paths = records(&output)
            .into_iter()
            .map(path_from_git)
            .collect::<Result<BTreeSet<_>>>()?;
        Ok(paths.into_iter().collect())
    }

    /// Tree-only inventory. Keep the usual single ls-files call. Git collapses
    /// untracked directories here, but status -uall already lists their files.
    pub fn tree_paths(&self, snapshot: &Snapshot) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
        let output = self.git(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--directory",
            "--exclude-standard",
        ])?;
        let mut files = BTreeSet::new();
        let mut directories = Vec::new();
        for raw in records(&output) {
            if let Some(dir) = raw.strip_suffix(b"/") {
                let path = path_from_git(dir)?;
                validate_path(&path)?;
                directories.push(path);
            } else {
                files.insert(path_from_git(raw)?);
            }
        }
        files.extend(
            snapshot
                .changes
                .iter()
                .filter(|c| c.untracked() && !c.path.as_os_str().as_encoded_bytes().ends_with(b"/"))
                .map(|c| c.path.clone()),
        );
        Ok((files.into_iter().collect(), directories))
    }

    pub fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        self.working_content(path)?.context("File does not exist")
    }

    pub fn read_revision(&self, revision: &str, path: &Path) -> Result<Vec<u8>> {
        let commit = self.resolve(revision, "tree")?;
        self.object_content(&commit, path)?
            .context("File does not exist in the requested revision")
    }

    pub fn stage(&self, path: &Path) -> Result<()> {
        self.write(|| {
            self.validate_worktree_path(path)?;
            self.git_path(&["add", "--"], path)?;
            Ok(())
        })
    }

    pub fn unstage(&self, path: &Path) -> Result<()> {
        self.write(|| {
            validate_path(path)?;
            if self.optional_resolve("HEAD", "commit")?.is_some() {
                self.git_path(&["restore", "--staged", "--"], path)?;
            } else {
                self.git_path(&["rm", "--cached", "-f", "--"], path)?;
            }
            Ok(())
        })
    }

    /// Commit exactly one tracked working file. Unrelated staged paths stay staged.
    pub fn commit_file(&self, path: &Path, expected: &[u8], message: &str) -> Result<()> {
        ensure!(!message.trim().is_empty(), "Commit message is empty");
        self.write(|| {
            self.validate_worktree_path(path)?;
            self.git(&["symbolic-ref", "--quiet", "HEAD"])?;
            let changes = self.status()?;
            ensure!(
                !changes.iter().any(Change::conflicted),
                "Unresolved conflicts"
            );
            ensure!(
                changes
                    .iter()
                    .any(|c| c.path == path && c.index == ' ' && c.worktree == 'M'),
                "Only tracked, unstaged modifications can be committed here"
            );
            ensure!(
                self.read_file(path)? == expected,
                "File changed since preview"
            );
            self.git_path(&["commit", "--only", "-m", message, "--"], path)?;
            Ok(())
        })
    }

    pub fn commit(&self, message: &str) -> Result<()> {
        ensure!(!message.trim().is_empty(), "Commit message is empty");
        self.write(|| {
            self.git(&["symbolic-ref", "--quiet", "HEAD"])?;
            self.git(&["commit", "-m", message])?;
            Ok(())
        })
    }

    pub fn branch_create(&self, name: &str) -> Result<()> {
        self.check_branch_name(name)?;
        self.write(|| {
            self.git(&["branch", "--", name])?;
            Ok(())
        })
    }

    fn tracking_branch(&self, remote: &str) -> Result<Option<String>> {
        let refs = self.references()?;
        ensure!(
            refs.iter().any(|r| r.name == remote),
            "Remote reference does not exist"
        );
        Ok(refs
            .into_iter()
            .find(|r| r.upstream.as_deref() == Some(remote))
            .map(|r| r.name))
    }

    /// Use the same local branch as branch_switch. A registered path may
    /// have disappeared or been replaced by an unrelated repository.
    pub fn branch_worktree(&self, name: &str) -> Result<Option<PathBuf>> {
        validate_revision(name)?;
        let branch = if name.starts_with("refs/remotes/") {
            let Some(local) = self.tracking_branch(name)? else {
                return Ok(None);
            };
            local
        } else if name.starts_with("refs/heads/") {
            name.to_owned()
        } else {
            return Ok(None);
        };
        let output = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        let mut path = None;
        for field in output.split(|b| *b == 0) {
            if field.is_empty() {
                path = None;
            }
            if let Some(raw) = field.strip_prefix(b"worktree ") {
                path = Some(path_from_git(raw)?);
            }
            if field.strip_prefix(b"branch ") != Some(branch.as_bytes()) {
                continue;
            }
            let path = path.context(tr("未找到工作树路径"))?;
            let problem = || {
                tf!(
                    "分支已在其他工作树中检出，请检查目录 {}",
                    "Branch checked out in another worktree. Check {}",
                    path.display()
                )
            };
            let root = fs::canonicalize(&path).with_context(problem)?;
            let linked = Self::open_with_options(&root, Some(self.git.clone()), self.token.clone())
                .with_context(problem)?;
            ensure!(
                linked.root == root
                    && Arc::ptr_eq(&self.writes, &linked.writes)
                    && linked
                        .run(&["symbolic-ref", "--quiet", "HEAD"], None, &[0, 1])?
                        .strip_suffix(b"\n")
                        == Some(branch.as_bytes()),
                "{}",
                problem()
            );
            return Ok(Some(root));
        }
        Ok(None)
    }

    pub fn branch_switch(&self, name: &str) -> Result<()> {
        validate_revision(name)?;
        self.write(|| {
            if let Some(tag) = name.strip_prefix("refs/tags/") {
                ensure!(!tag.is_empty(), "Missing tag name");
                let target = self.resolve(name, "commit")?;
                self.git(&["switch", "--detach", "--", &target])?;
            } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
                if let Some(local) = self.tracking_branch(name)? {
                    self.git(&[
                        "switch",
                        "--no-guess",
                        "--",
                        local.trim_start_matches("refs/heads/"),
                    ])?;
                } else {
                    let (_, local) = remote
                        .split_once('/')
                        .context("Remote branch name is invalid")?;
                    self.check_branch_name(local)?;
                    self.git(&["switch", "--track", "-c", local, "--", name])?;
                }
            } else {
                let local = name.strip_prefix("refs/heads/").unwrap_or(name);
                self.check_branch_name(local)?;
                self.git(&["switch", "--no-guess", "--", local])?;
            }
            Ok(())
        })
    }

    fn check_branch_name(&self, name: &str) -> Result<()> {
        validate_revision(name)?;
        ensure!(!name.starts_with("@{"), "Invalid branch name");
        self.git(&["check-ref-format", "--branch", name])?;
        Ok(())
    }

    pub fn fetch(&self) -> Result<()> {
        self.write(|| {
            self.git(&["fetch"])?;
            Ok(())
        })
    }

    pub fn pull(&self) -> Result<()> {
        self.write(|| {
            self.git(&["pull", "--no-rebase", "--ff-only", "--no-autostash"])?;
            Ok(())
        })
    }

    pub fn stash_save(&self, message: &str) -> Result<()> {
        self.stash_save_with_untracked(message, true)
    }

    pub fn stash_save_with_untracked(&self, message: &str, include_untracked: bool) -> Result<()> {
        self.write(|| {
            // Count reflog entries, not unique IDs. Two pushes can produce
            // the same commit, and a clean push exits successfully.
            let before = self.stashes()?.len();
            // Push has no user pathspecs. Git's internal cleanup of untracked
            // files uses a magic pathspec that must not be treated literally.
            let mut args = vec!["--no-literal-pathspecs", "stash", "push"];
            if include_untracked {
                args.push("--include-untracked");
            }
            if !message.trim().is_empty() {
                args.extend(["-m", message]);
            }
            self.git(&args)?;
            ensure!(
                self.stashes()?.len() > before,
                tr("没有可贮藏的修改，未创建新贮藏")
            );
            Ok(())
        })
    }

    pub fn stash_apply(&self, id: &str) -> Result<()> {
        self.stash_action("apply", id, None)
    }

    pub fn stash_pop(&self, id: &str) -> Result<()> {
        self.stash_action("pop", id, None)
    }

    pub fn stash_drop(&self, id: &str) -> Result<()> {
        self.stash_action("drop", id, None)
    }

    pub fn restore_stash_to(&self, id: &str, branch: &str, remove: bool) -> Result<()> {
        self.stash_action(if remove { "pop" } else { "apply" }, id, Some(branch))
    }

    fn stash_action(&self, action: &str, id: &str, target: Option<&str>) -> Result<()> {
        self.write(|| {
            if let Some(target) = target {
                let current = self.current_ref()?;
                ensure!(
                    current.strip_prefix("refs/heads/").unwrap_or(&current) == target,
                    tr("当前分支已改变，请重新确认")
                );
            }
            let mut entry = self.lookup_stash(id, action != "apply")?;
            if action != "drop" {
                self.git(&["stash", "apply", "--index", "--", &entry.id])?;
            }
            if action == "pop" {
                // A concurrent push may have moved the selector during apply.
                entry = self.lookup_stash(&entry.id, true)?;
            }
            if action != "apply" {
                self.git(&["stash", "drop", "--", &entry.selector])?;
            }
            Ok(())
        })
    }

    fn stash_entry(&self, id: &str) -> Result<Stash> {
        self.lookup_stash(id, false)
    }

    fn lookup_stash(&self, id: &str, for_removal: bool) -> Result<Stash> {
        let entries = self.stashes()?;
        let entry = entries
            .iter()
            .find(|entry| entry.id == id || entry.selector == id)
            .context(tr("贮藏已失效，请刷新"))?;
        if for_removal {
            ensure!(
                entries.iter().filter(|e| e.id == entry.id).count() == 1,
                tr("多条贮藏指向同一提交，无法安全移除。请刷新并检查重复记录。")
            );
        }
        Ok(entry.clone())
    }

    fn working_content(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        validate_path(path)?;
        worktree::read(&self.root, path)
    }

    fn validate_worktree_path(&self, path: &Path) -> Result<()> {
        validate_path(path)?;
        let mut cursor = self.root.clone();
        let mut components = path.components().peekable();
        while let Some(component) = components.next() {
            cursor.push(component);
            if components.peek().is_none() {
                break;
            }
            match fs::symlink_metadata(&cursor) {
                Ok(metadata) => {
                    ensure!(
                        !metadata.file_type().is_symlink() && metadata.is_dir(),
                        "File path traverses a symlink or non-directory"
                    );
                    ensure!(
                        fs::canonicalize(&cursor)?.starts_with(&self.root),
                        "File path escapes the repository"
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn object_content(&self, prefix: &str, path: &Path) -> Result<Option<Vec<u8>>> {
        validate_path(path)?;
        let mut spec = OsString::from(format!("{prefix}:"));
        for (index, component) in path.components().enumerate() {
            if index > 0 {
                spec.push("/");
            }
            spec.push(component.as_os_str());
        }
        let output = self.run_os(
            &[OsString::from("cat-file"), OsString::from("blob"), spec],
            None,
            &[0, 128],
        )?;
        Ok((output.code == Some(0)).then_some(output.stdout))
    }

    fn resolve(&self, revision: &str, kind: &str) -> Result<String> {
        self.optional_resolve(revision, kind)?
            .context("Git revision does not exist or has the wrong object type")
    }

    fn optional_resolve(&self, revision: &str, kind: &str) -> Result<Option<String>> {
        validate_revision(revision)?;
        let spec = format!("{revision}^{{{kind}}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ];
        let output = self.run_os(&os_args(&args), None, &[0, 1])?;
        Ok((output.code == Some(0)).then(|| display(output.stdout).trim().into()))
    }

    fn write<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        let start = std::time::Instant::now();
        let _guard = loop {
            ensure!(!self.token.is_cancelled(), "Git operation cancelled");
            ensure!(
                start.elapsed() < self.timeout,
                "Timed out waiting for repository write"
            );
            match self.writes.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(8))
                }
            }
        };
        operation()
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, &[0])
    }

    fn git_path(&self, args: &[&str], path: &Path) -> Result<Vec<u8>> {
        self.run_os(&path_args(args, path), None, &[0])
            .map(|output| output.stdout)
    }

    fn run(&self, args: &[&str], input: Option<&[u8]>, accepted: &[i32]) -> Result<Vec<u8>> {
        self.run_os(&os_args(args), input, accepted)
            .map(|output| output.stdout)
    }

    fn run_os(
        &self,
        args: &[OsString],
        input: Option<&[u8]>,
        accepted: &[i32],
    ) -> Result<process::Output> {
        let output = process::run(
            &self.git,
            &self.root,
            args,
            input,
            self.timeout,
            &self.token,
        )?;
        if !output.code.is_some_and(|code| accepted.contains(&code)) {
            let operation = args
                .first()
                .and_then(|arg| arg.to_str())
                .unwrap_or("command");
            // Git and credential helpers can echo secrets in diagnostics.
            bail!(
                "Git {operation} failed (exit {:?}). Check repository state, Git configuration, and credentials for remote operations.",
                output.code
            );
        }
        Ok(output)
    }
}

fn os_args(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn path_args(args: &[&str], path: &Path) -> Vec<OsString> {
    let mut args = os_args(args);
    args.push(path.as_os_str().to_owned());
    args
}

fn validate_revision(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && !value.starts_with('-') && !value.contains('\0'),
        "Invalid Git revision"
    );
    Ok(())
}

fn validate_path(path: &Path) -> Result<()> {
    ensure!(!path.as_os_str().is_empty(), "File path is empty");
    for component in path.components() {
        let Component::Normal(name) = component else {
            bail!("File path must be repository relative");
        };
        ensure!(
            !name.eq_ignore_ascii_case(OsStr::new(".git")),
            "Git metadata paths are not supported"
        );
        #[cfg(windows)]
        {
            let name = name.to_string_lossy();
            ensure!(
                !name.contains(':') && !name.ends_with([' ', '.']),
                "Invalid Windows path component"
            );
        }
    }
    Ok(())
}

fn records(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .strip_suffix(&[0])
        .unwrap_or(bytes)
        .split(|&byte| byte == 0)
        .filter(|record| !record.is_empty())
        .collect()
}

fn path_from_git(bytes: &[u8]) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(
            std::str::from_utf8(bytes).context("Git path is not valid UTF-8")?,
        ))
    }
}

fn display(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}
