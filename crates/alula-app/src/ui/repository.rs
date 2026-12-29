use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

// Only the active project owns a build. Previously dispatched searches can
// finish using their own snapshot but cannot publish into the next project.
pub(super) struct SearchIndex {
    pub(super) index: alula_code::TextIndex,
    pub(super) cancel: Arc<AtomicBool>,
}

impl Drop for SearchIndex {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) struct ProjectFiles {
    pub root: PathBuf,
    pub repo: Option<Repository>,
    pub snapshot: Option<Snapshot>,
    pub files: Arc<Vec<PathBuf>>,
    pub folders: BTreeSet<PathBuf>,
}

impl ProjectFiles {
    fn read(
        path: &Path,
        git: PathBuf,
        token: CancellationToken,
        previous: Arc<Vec<PathBuf>>,
    ) -> anyhow::Result<Self> {
        let root = path.canonicalize()?;
        // A linked worktree has a .git file. Let Git handle both forms and
        // propagate errors from damaged repositories instead of hiding them.
        for dir in root.ancestors() {
            if dir.join(".git").try_exists()?
                || (dir.join("HEAD").is_file()
                    && dir.join("objects").is_dir()
                    && dir.join("refs").is_dir())
            {
                let repo = Repository::open_with_options(&root, Some(git), token.clone())?;
                let snapshot = repo.snapshot()?;
                let (mut files, untracked) = repo.tree_paths(&snapshot)?;
                // ls-files includes the old index entry after a worktree rename.
                // Keep deletions in Changes, not in the editable project tree.
                let removed: BTreeSet<_> = snapshot
                    .changes
                    .iter()
                    .filter(|change| change.worktree == 'D' && !change.conflicted())
                    .map(|change| &change.path)
                    .collect();
                if !removed.is_empty() {
                    files.retain(|path| !removed.contains(path));
                }
                let mut folders = untracked_folders(repo.root(), untracked, &files, &token)?;
                // A tracked file replaced with a folder still appears under
                // its old index path, even with ls-files --directory.
                for removed in removed {
                    for path in [Some(removed.as_path()), removed.parent()]
                        .into_iter()
                        .flatten()
                    {
                        if path.as_os_str().is_empty()
                            || folders.contains(path)
                            || has_file(&files, path)
                        {
                            continue;
                        }
                        let full = repo.root().join(path);
                        if full.canonicalize().is_ok_and(|p| p == full)
                            && std::fs::read_dir(full)
                                .is_ok_and(|mut entries| entries.next().is_none())
                        {
                            folders.insert(path.to_owned());
                        }
                    }
                }
                return Ok(Self {
                    root: repo.root().to_owned(),
                    repo: Some(repo),
                    snapshot: Some(snapshot),
                    files: Arc::new(files),
                    folders,
                });
            }
        }

        // A refresh still visits every entry. Borrow native names from the
        // sorted inventory so an unchanged folder needs no second path list.
        let mut missing = std::collections::HashSet::with_capacity(previous.len());
        for file in previous.iter() {
            anyhow::ensure!(!token.is_cancelled(), tr("已取消打开文件夹"));
            missing.insert(file.as_os_str());
        }
        let mut added = Vec::new();
        let mut folders = BTreeSet::new();
        let mut pending = vec![PathBuf::new()];
        while let Some(mut dir) = pending.pop() {
            anyhow::ensure!(!token.is_cancelled(), tr("已取消打开文件夹"));
            let entries = match std::fs::read_dir(root.join(&dir)) {
                Ok(entries) => entries,
                Err(e) if dir.as_os_str().is_empty() => return Err(e.into()),
                Err(_) => continue,
            };
            let mut empty = true;
            for entry in entries.flatten() {
                anyhow::ensure!(!token.is_cancelled(), tr("已取消打开文件夹"));
                let name = entry.file_name();
                if name.eq_ignore_ascii_case(".git") {
                    continue;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if !kind.is_dir() && !kind.is_file() {
                    continue;
                }
                empty = false;
                // Reuse one scratch path. Clones keep only the occupied bytes.
                dir.push(name);
                if kind.is_dir() {
                    pending.push(dir.clone());
                } else if !missing.remove(dir.as_os_str()) {
                    added.push(dir.clone());
                }
                dir.pop();
            }
            if empty && !dir.as_os_str().is_empty() {
                folders.insert(dir);
            }
        }
        let files = if added.is_empty() && missing.is_empty() {
            previous
        } else {
            // Only new names need sorting. Merge surviving paths in their
            // original component order, including non-UTF-8 names.
            added.sort_unstable();
            let kept = previous.len() - missing.len();
            if kept == 0 {
                added.shrink_to_fit();
                Arc::new(added)
            } else {
                let mut files = Vec::with_capacity(kept + added.len());
                let mut added = added.into_iter().peekable();
                for old in previous.iter() {
                    anyhow::ensure!(!token.is_cancelled(), tr("已取消打开文件夹"));
                    if missing.contains(old.as_os_str()) {
                        continue;
                    }
                    while let Some(path) = added.next_if(|path| path < old) {
                        files.push(path);
                    }
                    files.push(old.clone());
                }
                files.extend(added);
                Arc::new(files)
            }
        };
        Ok(Self {
            root,
            repo: None,
            snapshot: None,
            files,
            folders,
        })
    }
}

fn has_file(files: &[PathBuf], path: &Path) -> bool {
    let i = files.partition_point(|file| file.as_path() < path);
    files.get(i).is_some_and(|file| file.starts_with(path))
}

// Git only reports the top of each untracked subtree. Descend into those
// roots alone and keep directories that cannot be inferred from a file.
fn untracked_folders(
    root: &Path,
    untracked: Vec<PathBuf>,
    files: &[PathBuf],
    token: &CancellationToken,
) -> anyhow::Result<BTreeSet<PathBuf>> {
    let mut result = BTreeSet::new();
    for dir in untracked {
        let base = root.join(dir);
        if !base.canonicalize().is_ok_and(|path| path == base) || base.join(".git").exists() {
            continue;
        }
        let walk = ignore::WalkBuilder::new(&base)
            .hidden(false)
            .ignore(false)
            .filter_entry(|entry| {
                entry.file_type().is_some_and(|kind| kind.is_dir())
                    && !entry.file_name().eq_ignore_ascii_case(".git")
                    && !entry.path().join(".git").exists()
            })
            .build();
        for entry in walk.flatten() {
            anyhow::ensure!(!token.is_cancelled(), tr("已取消打开文件夹"));
            let path = entry.path().strip_prefix(root)?;
            if !has_file(files, path) {
                result.insert(path.to_owned());
            }
        }
    }
    Ok(result)
}

impl Workspace {
    // A file added elsewhere can change the set of implementations even
    // if neither the selected source nor its previous destinations changed.
    pub(super) fn invalidate_project_results(&mut self) {
        self.recent_search = None;
        self.reading.jumps.clear();
    }

    pub(super) fn project_ready(&self) -> bool {
        self.plain_folder || self.snapshot.is_some()
    }

    #[cfg(test)]
    pub(super) fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_project(path, true, None, cx)
    }
    pub(super) fn load_project(
        &mut self,
        path: PathBuf,
        explicit: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        // Restoring a workspace or switching tabs may reorder existing history only.
        self.pending_files.clear();
        self.record_on_open = explicit || self.settings.recent_projects.contains(&path);
        self.park_project(cx);
        self.server = self.go.server(&self.settings);
        self.feedback = None;
        self.toast = None;
        self.git_identity = None;
        self.log.clear();
        self.remote.cancel();
        self.clear_search();
        self.overlay = Overlay::None;
        self.page = Page::Code;
        self.primary_page = Page::Code;
        self.return_page = Page::Code;
        self.refresh_selected = false;
        self.selected_stash = None;
        self.stash_prompt = None;
        self.reset_worktrees();
        self.reveal_stash = false;
        self.active_compare = None;
        self.staged = false;
        self.dialog = Dialog::None;
        self.file_find_visible = false;
        self.reading_expanded = false;
        self.file_cancel.cancel();
        self.stop_automatic_refresh();
        self.operation_cancel.cancel();
        self.clear_index();
        self.repo_generation += 1;
        self.session.switch_repository();
        self.merge = None;
        self.parked_merge = None;
        self.saved_merges.clear();
        self.search_cancel.store(true, Ordering::Relaxed);
        self.terminal_maximized = false;
        self.terminal = Default::default();
        self.root = Some(path.clone());
        self.snapshot = None;
        self.review_repo = None;
        self.plain_folder = false;
        self.files = Arc::new(vec![]);
        self.tree = Arc::default();
        self.selected = None;
        self.history.clear();
        self.history_more = false;
        self.review_scroll = Default::default();
        self.diff_scroll = Default::default();
        self.timeline = Default::default();
        self.tree_info = Default::default();
        self.timeline.branch = (!self.settings.git_all_branches).then(|| "HEAD".to_string());
        self.drawers.clear_outline();
        self.drawers = Default::default();
        self.sidebar_review = Default::default();
        self.comparison = Default::default();
        self.tools = Default::default();
        self.last_fetch = Instant::now();

        self.history_anchor = None;
        self.attribution = None;
        self.history_loading = false;
        self.compared_files.clear();
        self.unload_document();
        self.recent_search = None;
        self.selected_commit = None;
        self.editing_conflict = false;
        self.busy = false;
        if let Some(window) = window
            && self.reactivate_project(&path, window, cx)
        {
            return;
        }
        self.status = tr("正在打开项目…").into();
        self.refresh(cx);
    }
    pub(super) fn stop_automatic_refresh(&mut self) {
        self.stop_remote_check();
        self.stop_local_refresh();
    }
    pub(super) fn stop_local_refresh(&mut self) {
        if let Some(token) = self.automatic_refresh.take() {
            token.cancel()
        }
    }
    pub(super) fn stop_remote_check(&mut self) {
        self.remote_check_pending = false;
        if let Some(token) = self.remote_check.take() {
            token.cancel();
        }
    }
    pub(super) fn poll_remote_check(&mut self) {
        let minutes = self.settings.periodic_fetch_minutes;
        if minutes == 0 || self.snapshot.is_none() {
            return;
        }
        // Coalesce an elapsed timer and a project/branch change. Wait for the
        // fresh local snapshot when restoring a cached tab, never its old tip.
        if self.last_fetch.elapsed() >= Duration::from_secs(60 * u64::from(minutes)) {
            self.remote_check_pending = true;
            self.last_fetch = Instant::now();
        }
        if !self.remote_check_pending
            || self.remote_check.is_some()
            || self.automatic_refresh.is_some()
            || self.busy
            || self.overlay != Overlay::None
            || self.dialog != Dialog::None
            || self.tools.menu.is_some()
            || self.editing_conflict
            || self.page == Page::Settings
        {
            return;
        }
        self.remote_check_pending = false;
        self.last_fetch = Instant::now();
        let (Some(root), Some(snapshot)) = (self.root.as_deref(), self.snapshot.as_ref()) else {
            return;
        };
        let Some(branch) = snapshot.tracked_branch().cloned() else {
            return;
        };
        let known = snapshot.review.tracking.as_ref().map(|t| t.target.clone());
        let open = self.review_reader(root);
        let generation = self.repo_generation;
        let tx = self.sender.clone();
        let token = CancellationToken::default();
        self.remote_check = Some(token.clone());
        std::thread::spawn(move || {
            let result = open(token.clone()).and_then(|repo| {
                repo.fetch_if_upstream_changed()?;
                repo.updated_tracking(&branch, known.as_deref())
            });
            let _ = tx.send(Response::RemoteCheck(generation, token, result));
        });
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read_snapshot(false, cx)
    }
    pub(super) fn read_snapshot(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if self.busy || (automatic && self.automatic_refresh.is_some()) {
            return;
        }
        let Some(path) = self.root.clone() else {
            return;
        };
        self.last_refresh = Instant::now();
        let token = CancellationToken::default();
        if automatic {
            self.automatic_refresh = Some(token.clone());
        } else {
            self.stop_automatic_refresh();
            self.busy = true;
            self.operation_cancel = token.clone();
            self.invalidate_project_results();
            cx.notify();
        }
        let generation = self.repo_generation;
        let tx = self.sender.clone();
        let git = self.git_path();
        let refreshing = self.project_ready();
        let previous = if self.plain_folder {
            self.files.clone()
        } else {
            Arc::default()
        };
        std::thread::spawn(move || {
            let result =
                ProjectFiles::read(&path, git, token.clone(), previous).and_then(|project| {
                    // A new repository above an open folder must not rebase existing tabs or drafts.
                    anyhow::ensure!(
                        !refreshing || project.root == path,
                        tr("项目根目录已改变，请重新打开项目")
                    );
                    Ok(project)
                });
            let _ = tx.send(Response::Open(
                generation,
                automatic.then_some(token),
                result,
            ));
        });
    }
    pub(super) fn choose_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.pick_paths(
            PathPromptOptions {
                files: true,
                directories: true,
                multiple: true,
                prompt: Some(tr("打开").into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Some(paths)) = result.await {
                let _ = weak.update_in(cx, |this, w, cx| this.open_paths(&paths, w, cx));
            }
        })
        .detach();
    }
    pub(super) fn request_open(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_project(path, true, window, cx)
    }
    pub(super) fn request_project(
        &mut self,
        path: PathBuf,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_local_project(window, cx);
        let current = self.root.as_ref() == Some(&path) && self.project_ready();
        if current && !explicit && self.overlay == Overlay::None {
            return;
        }
        if !current && ((self.busy && self.project_ready()) || self.has_any_edits(cx)) {
            if self.overlay == Overlay::Projects {
                self.close_overlay(window, cx);
            }
            self.warn_switch(tr("切换项目"), cx);
            return;
        }
        self.close_overlay(window, cx);
        self.overlay = Overlay::None;
        if current {
            if explicit {
                self.settings.record_project(path);
                self.save_settings();
            }
            return;
        }
        self.load_project(path, explicit, Some(window), cx)
    }
    pub(super) fn clear_index(&mut self) {
        self.text_index = None;
        self.index_cancel.store(true, Ordering::Relaxed);
        self.index_path = None;
        self.index_ready = false;
        self.indexing = false;
    }
    pub(super) fn refresh_text_index(&mut self) {
        // Small changes use the original filters plus live reads for new
        // files. Rebuild when the inventory grows or shrinks substantially.
        if let Some(state) = &mut self.text_index
            && state.index.realign(self.files.clone())
        {
            return;
        }
        self.start_text_index();
    }
    pub(super) fn start_text_index(&mut self) {
        self.text_index = None;
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.files.is_empty() || !cfg!(any(target_os = "macos", target_os = "linux")) {
            return;
        }
        let files = self.files.clone();
        let limit = alula_code::scan_file_bytes(self.settings.scan_file_mib);
        let index = alula_code::TextIndex::for_inventory(files.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        self.text_index = Some(SearchIndex {
            index: index.clone(),
            cancel: cancel.clone(),
        });
        std::thread::spawn(move || {
            let _ = index.populate(&root, &files, limit, &cancel);
        });
    }
    pub(super) fn start_index(&mut self) {
        self.update_index(false)
    }
    pub(super) fn update_index(&mut self, automatic: bool) {
        if self.snapshot.is_none() {
            return;
        }
        let (Some(root), Some(store)) = (self.root.clone(), self.settings_store.as_ref()) else {
            return;
        };
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        root.hash(&mut hasher);
        let directory = store.path().parent().unwrap().join("indexes");
        let path = directory.join(format!("{:x}.sqlite", hasher.finish()));
        self.index_path = Some(path.clone());
        self.last_index = Instant::now();
        self.indexing = true;
        self.index_generation += 1;
        let q = self.index_generation;
        self.index_cancel.store(true, Ordering::Relaxed);
        self.index_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.index_cancel.clone();
        let generation = self.repo_generation;
        let tx = self.sender.clone();
        let git = self.git_path();
        let scan_mib = self.settings.scan_file_mib;
        std::thread::spawn(move || {
            let result = (|| {
                std::fs::create_dir_all(directory)?;
                // Cargo run may build the application alone. Only use a
                // sibling executable inside the packaged application.
                let worker = std::env::current_exe()
                    .ok()
                    .filter(|p| p.ends_with("Contents/MacOS/Alula"))
                    .map(|p| p.with_file_name("alula-index"));
                refresh_index(worker.as_deref(), &root, &path, &git, scan_mib, &cancel)
            })();
            let _ = tx.send(Response::Indexed(generation, q, automatic, result));
        });
    }
    // Reuse only repository discovery. Each read still gets a fresh token
    // and reads the actual Git objects, index and working files on its worker.
    pub(super) fn review_reader(
        &self,
        root: &Path,
    ) -> impl FnOnce(CancellationToken) -> anyhow::Result<Repository> + use<> {
        let git = self.git_path();
        let repo = self
            .review_repo
            .as_ref()
            .filter(|r| r.root() == root && r.git_executable() == git)
            .cloned();
        let root = root.to_owned();
        move |token| match repo {
            Some(repo) => Ok(repo.with_cancellation(token)),
            None => Repository::open_with_options(root, Some(git), token),
        }
    }

    pub(super) fn git_path(&self) -> PathBuf {
        self.settings
            .git_executable
            .clone()
            .or_else(|| alula_platform::detect_git().ok())
            .unwrap_or_else(|| "git".into())
    }
}

// A parser and SQLite can leave large resident pages even after being dropped.
// Reclaim the entire writer on exit. Keep a fallback for unbundled builds.
pub(super) fn refresh_index(
    worker: Option<&Path>,
    root: &Path,
    db: &Path,
    git: &Path,
    scan_mib: u32,
    cancel: &AtomicBool,
) -> anyhow::Result<usize> {
    use std::process::{Command, Stdio};
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), tr("索引已取消"));
    if let Some(worker) = worker
        && let Ok(mut child) = Command::new(worker)
            .arg(root)
            .arg(db)
            .arg(git)
            .arg(scan_mib.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    {
        // The helper writes only a number or a bounded diagnostic. Do not
        // call wait_with_output before exit because it also closes stdin.
        while child.try_wait()?.is_none() {
            if cancel.load(Ordering::Relaxed) {
                drop(child.stdin.take());
                child.wait()?;
                anyhow::bail!(tr("索引已取消"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let output = child.wait_with_output()?;
        anyhow::ensure!(
            output.status.success(),
            tf!(
                "索引失败 {}",
                "Indexing failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
        );
        return Ok(std::str::from_utf8(&output.stdout)?.trim().parse()?);
    }
    let options = SearchOptions {
        max_file_bytes: alula_code::scan_file_bytes(scan_mib),
        git_executable: Some(git.to_owned()),
        ..Default::default()
    };
    Ok(alula_code::SymbolIndex::open(db)?
        .refresh(root, &options, cancel)?
        .indexed)
}

#[cfg(test)]
mod tests {
    use super::{CancellationToken, ProjectFiles};

    #[test]
    fn plain_folder_refresh_reuses_compact_sorted_paths() {
        use std::{fs, path::PathBuf, process::Command, sync::Arc};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for repo in ["a", "z"] {
            assert!(
                Command::new("git")
                    .current_dir(root)
                    .args(["init", "-q", repo])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let deep = "z/folder-with-a-long-name/源码/leaf.rs";
        let paths = ["a/first", "a-", deep, "z/last"].map(PathBuf::from);
        for path in &paths {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), "initial").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("z", root.join("alias")).unwrap();

        let read = |old| {
            ProjectFiles::read(root, "git".into(), CancellationToken::default(), old).unwrap()
        };
        let first = read(Arc::default());
        assert!(first.snapshot.is_none());
        assert_eq!(first.files.as_slice(), paths);
        let leaf = &first.files[2];
        assert_eq!(leaf.capacity(), leaf.as_os_str().len());

        fs::create_dir(root.join("empty")).unwrap();
        fs::write(root.join(deep), "changed").unwrap();
        let same = read(first.files.clone());
        assert!(Arc::ptr_eq(&first.files, &same.files));
        assert!(same.folders.contains(std::path::Path::new("empty")));

        fs::rename(root.join("a/first"), root.join("a/new")).unwrap();
        fs::remove_file(root.join("z/last")).unwrap();
        for path in ["0", "zz"] {
            fs::write(root.join(path), "").unwrap();
        }
        let changed = read(first.files.clone());
        assert_eq!(first.files.as_slice(), paths);
        assert_eq!(
            changed.files.as_slice(),
            ["0", "a/new", "a-", deep, "zz"].map(PathBuf::from)
        );
        let again = read(changed.files.clone());
        assert!(Arc::ptr_eq(&changed.files, &again.files));
    }

    #[test]
    fn tree_keeps_empty_folders_separate_from_files_and_respects_git_ignores() {
        use std::{fs, path::Path, process::Command};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in [
            "src/empty",
            "drafts/.hidden",
            "drafts/sub/空",
            "drafts/skip/child",
            "target/cache",
        ] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::write(root.join("src/main.rs"), "").unwrap();
        fs::write(root.join("drafts/.gitignore"), "skip/\n").unwrap();
        fs::write(root.join("drafts/sub/new.md"), "note").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("target"), root.join("drafts/link")).unwrap();
        for args in [&["init", "-q"][..], &["add", ".gitignore", "src/main.rs"]] {
            assert!(
                Command::new("git")
                    .current_dir(&root)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let read = || {
            ProjectFiles::read(&root, "git".into(), Default::default(), Default::default()).unwrap()
        };
        let project = read();
        let repo = project.repo.as_ref().unwrap();
        assert_eq!(*project.files, repo.files().unwrap());
        assert!(project.files.contains(&"drafts/sub/new.md".into()));
        assert_eq!(
            project.folders,
            ["src/empty", "drafts/.hidden", "drafts/sub/空"]
                .map(Into::into)
                .into()
        );
        let before = repo.status().unwrap();
        alula_code::create_project_folder(&root, Path::new("drafts/sub/第二个")).unwrap();
        assert!(read().folders.contains(Path::new("drafts/sub/第二个")));
        assert_eq!(repo.status().unwrap(), before);
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args(["init", "-q", "nested"])
                .status()
                .unwrap()
                .success()
        );
        fs::create_dir_all(root.join("nested/private/empty")).unwrap();
        let project = read();
        assert!(
            !project
                .folders
                .iter()
                .chain(project.files.iter())
                .any(|p| p.starts_with("nested"))
        );
        fs::remove_file(root.join("src/main.rs")).unwrap();
        fs::create_dir(root.join("src/main.rs")).unwrap();
        let project = read();
        assert!(!project.files.contains(&"src/main.rs".into()));
        assert!(project.folders.contains(Path::new("src/main.rs")));
    }

    #[test]
    fn folder_detection_preserves_repository_errors_and_project_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let nested = root.join("src");
        std::fs::create_dir(&nested).unwrap();
        let read = || {
            ProjectFiles::read(
                &nested,
                "git".into(),
                CancellationToken::default(),
                Default::default(),
            )
        };
        assert_eq!(read().unwrap().root, nested);
        let token = CancellationToken::default();
        token.cancel();
        assert!(ProjectFiles::read(&nested, "git".into(), token, Default::default()).is_err());
        assert!(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        let project = read().unwrap();
        assert_eq!(project.root, root);
        assert!(project.snapshot.is_some());
        assert!(
            ProjectFiles::read(
                &nested,
                root.join("missing-git"),
                CancellationToken::default(),
                Default::default()
            )
            .is_err()
        );
    }
}
