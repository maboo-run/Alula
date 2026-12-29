use super::*;
use alula_platform::LineAnchor;
use alula_platform::i18n::tr;
use alula_platform::tf;

enum Load {
    Open,
    FromMerge(Option<Arc<review_code::Snapshot>>),
    Jump(Option<LineAnchor>),
    Markdown(String),
    Travel(bool, usize),
}

pub(super) struct Jump {
    key: RequestKey,
    serial: u64,
    page: Page,
    path: PathBuf,
    travel: Option<(bool, usize)>,
    from_merge: bool,
    snapshot: Option<Arc<review_code::Snapshot>>,
}

impl Jump {
    pub fn current(&self, s: &Workspace) -> bool {
        s.session.accepts(&self.key)
            && s.reading.serial == self.serial
            && s.page == self.page
            && s.editing_conflict == self.from_merge
            && self
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| snapshot.current(s))
            && s.overlay == Overlay::None
            && s.dialog == Dialog::None
            && self.travel.is_none_or(|(back, offset)| {
                s.session
                    .destination(back)
                    .is_some_and(|d| d.path == self.path && d.offset == offset)
            })
    }
}

// A diff jump takes precedence over the last caret, even in a parked draft.
// Use the nearest surviving row if the original line has changed.
fn anchor_offset(
    source: &navigation::SourceId,
    text: &str,
    a: LineAnchor,
    from_diff: bool,
) -> usize {
    navigation::restore_line(
        source.clone(),
        text,
        navigation::Position {
            row: a.row,
            byte: a.byte,
        },
        a.digest,
    )
    .ok()
    .and_then(|t| t.position.offset(text))
    .unwrap_or_else(|| {
        if from_diff {
            text.split_inclusive('\n')
                .take(a.row.min(text.lines().count().saturating_sub(1)))
                .map(str::len)
                .sum()
        } else {
            0
        }
    })
}
impl Workspace {
    // A closed tab or an empty review must not retain the previous file's
    // backing allocations, decorations or diff. Inactive source drafts live in Tools.
    pub(super) fn unload_document(&mut self) {
        if let Some(pic) = self.picture.take() {
            self.retired_images.push(pic.image);
        }
        self.rendered = None;
        self.tools.image_prompt = None;
        self.tools.controls = Default::default();
        self.tools.tables = Default::default();
        self.tools.split = None;
        self.tools.live = None;
        self.tools.live_task = None;
        self.content = String::new();
        self.original = String::new();
        self.raw_patch = Vec::new();
        self.content_loaded = false;
        self.load_error = None;
        self.reading.overview = None;
        self.annotations = None;
        self.tools.blame_enabled = false;
        self.tools.blame_cancel.cancel();
        self.attribution = None;
        self.words = Default::default();
        self.folding = Default::default();
        self.source_changes = Default::default();
        self.tools.menu = None;
        self.tools.last_edit = None;
        self.tools.restoring_draft = false;
        self.tools.disk = Default::default();
        self.set_rows(vec![]);
    }
    pub(super) fn prepare_document(&mut self) {
        self.source_tokens = Default::default();
        if self.lookup.review.is_some() {
            self.clear_search();
        }
        self.drawers.clear_outline();
        self.viewport.clear(false);
        self.comparison.authors = Default::default();
        self.tools.editing = false;
        self.tools.modified = false;
        self.tools.blame_seq += 1;
        self.unload_document();
    }

    // Never carry the previous document into the newly selected tab. Keep
    // Markdown switches quiet until the matching file or read error arrives.
    pub(super) fn loading_markdown(&self) -> bool {
        !self.content_loaded
            && self.load_error.is_none()
            && self.page == Page::Code
            && self.selected.as_deref().is_some_and(media::markdown)
    }

    pub(super) fn select_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.page == Page::Stashes {
            self.drawers.stash_path = Some(path.clone());
        }
        self.remember_position(cx);
        self.load_source(path, cx);
    }

    fn review_target(&self, page: Page) -> Option<DiffTarget> {
        match page {
            Page::Changes if self.staged => Some(DiffTarget::Staged),
            Page::Changes => Some(DiffTarget::Working),
            Page::Compare => self.active_compare.clone(),
            Page::History => self.selected_commit.clone().map(DiffTarget::Commit),
            _ => None,
        }
    }

    // Only coalesce sidebar clicks. A refresh or a Git write must still
    // re-read a mutable diff even when its path and scope have not changed.
    pub(super) fn activate_review_file(
        &mut self,
        path: PathBuf,
        staged: bool,
        cx: &mut Context<Self>,
    ) {
        if self.selected.as_ref() == Some(&path)
            && self.staged == staged
            && !self.editing_conflict
            && self.load_error.is_none()
        {
            let same = if self.content_loaded {
                // Changing the selected stash clears the file selection first.
                self.page == Page::Stashes || self.display.target == self.review_target(self.page)
            } else {
                !self.file_cancel.is_cancelled() && self.session.key().path.as_ref() == Some(&path)
            };
            if same {
                return;
            }
        }
        self.staged = staged;
        self.select_file(path, cx);
    }

    pub(super) fn has_worktree_file(&self, path: &Path) -> bool {
        self.tools.drafts.contains_key(path)
            || self
                .files
                .binary_search_by(|p| p.as_path().cmp(path))
                .is_ok()
                && !self.snapshot.as_ref().is_some_and(|s| {
                    s.changes
                        .iter()
                        .any(|c| c.path == path && c.worktree == 'D')
                })
    }

    pub(super) fn open_diff_line(
        &mut self,
        path: PathBuf,
        left: bool,
        number: usize,
        cx: &mut Context<Self>,
    ) {
        let row = self.rows.iter().position(|r| {
            let side = if left { &r.old } else { &r.new };
            side.as_ref().is_some_and(|line| line.number == number)
        });
        self.open_diff_row(path, row.unwrap_or(0), cx)
    }

    pub(super) fn open_diff_row(&mut self, path: PathBuf, row: usize, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&path) || !self.has_worktree_file(&path) {
            return;
        }
        // Deleted lines have no counterpart. Prefer the next surviving line,
        // or the last surviving line for a deletion at EOF.
        let (before, after) = self.rows.split_at(row.min(self.rows.len()));
        let line = after.iter().chain(before.iter().rev()).find_map(|r| {
            if self.page == Page::Compare && self.comparison.reversed {
                r.old.as_ref()
            } else {
                r.new.as_ref()
            }
        });
        self.open_worktree_line(
            path,
            line.map(|l| LineAnchor {
                row: l.number - 1,
                byte: 0,
                digest: navigation::line_digest(&l.text),
            }),
            cx,
        )
    }

    pub(super) fn open_merge_tab(
        &mut self,
        path: PathBuf,
        snapshot: Option<review_code::Snapshot>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.tools.saving {
            self.warn_switch(tr("切换文件"), cx);
        } else if self.editing_conflict {
            self.load_source_at(path, Load::FromMerge(snapshot.map(Arc::new)), cx);
        }
    }

    pub(super) fn open_markdown_link(
        &mut self,
        path: PathBuf,
        fragment: String,
        cx: &mut Context<Self>,
    ) {
        if self.tools.saving || self.editing_conflict {
            self.warn_switch(tr("切换文件"), cx);
        } else if !path.is_absolute() {
            self.load_source_at(path, Load::Markdown(fragment), cx);
        }
    }

    pub(super) fn open_worktree_line(
        &mut self,
        path: PathBuf,
        line: Option<LineAnchor>,
        cx: &mut Context<Self>,
    ) {
        if self.tools.saving || self.editing_conflict {
            self.warn_switch(tr("切换文件"), cx);
            return;
        }
        self.load_source_at(path, Load::Jump(line), cx);
    }

    // Change the active page, tab and reader together after the worker has
    // verified the destination. Until then the previous view remains usable.
    pub(super) fn accept_jump(
        &mut self,
        jump: Jump,
        file: FileContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tools.saving || (jump.from_merge && self.busy) {
            self.warn_switch(tr("切换文件"), cx);
            return;
        }
        self.remember_position(cx);
        if jump.from_merge {
            if !self.park_merge(cx) {
                return;
            }
        } else if !self.park_before_open(&jump.path, cx) {
            return;
        }
        let path = jump.path;
        // Commit the history move only after the destination has loaded.
        if let Some((backwards, _)) = jump.travel {
            if backwards {
                self.session.back();
            } else {
                self.session.forward();
            }
        }
        if !jump.from_merge {
            self.remember_git_tab();
            if self.page == Page::Changes {
                self.remember_working_diff();
            }
        }
        self.drawers.browsing = false;
        let from_review =
            !jump.from_merge && matches!(self.page, Page::Changes | Page::History | Page::Compare);
        self.remember_comparison();
        if self.page == Page::History {
            self.remember_history();
        }
        self.history_generation += 1;
        self.history_loading = false;
        self.listing_generation += 1;
        self.page = Page::Code;
        self.primary_page = Page::Code;
        self.history_anchor = None;
        let key = self.session.request(path.clone());
        self.selected = Some(path);
        self.prepare_document();
        self.reading.tab_mode = if jump.travel.is_some() {
            TabOpen::Restore
        } else {
            TabOpen::Keep
        };
        self.accept_file(key, file, window, cx);
        if from_review {
            self.session.mark_review_origin();
        }
        if jump.from_merge {
            self.focus.focus(window);
        }
    }
    pub(super) fn load_source(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_source_at(path, Load::Open, cx)
    }
    fn load_source_at(&mut self, path: PathBuf, load: Load, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.tools.menu = None;
        self.file_cancel.cancel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.file_cancel = CancellationToken::from_flag(cancelled.clone());
        let token = self.file_cancel.clone();
        let requested = self.reading.pending.take();
        if requested.is_none() {
            self.reading.route = None;
        }
        self.reading.invalidate();
        let source = self.reading.sources.get(&path).cloned();
        let jump = !matches!(load, Load::Open);
        let from_merge = matches!(load, Load::FromMerge(_));
        let snapshot = match &load {
            Load::FromMerge(s) => s.clone(),
            _ => None,
        };
        let version = snapshot.clone();
        let (line, travel, fragment) = match load {
            Load::Open | Load::FromMerge(_) => (None, None, None),
            Load::Jump(line) => (line, None, None),
            Load::Travel(back, offset) => (None, Some((back, offset)), None),
            Load::Markdown(fragment) => (None, None, Some(fragment)),
        };
        let page = if jump { Page::Code } else { self.page };
        if path.is_absolute() && (page != Page::Code || source.is_none()) {
            self.status = tr("依赖源码只支持阅读").into();
            return;
        }
        if !jump && !self.park_before_open(&path, cx) {
            return;
        }
        let key = if jump {
            self.session.key()
        } else {
            self.reading.tab_mode = TabOpen::Restore;
            self.session.request(path.clone())
        };
        let origin = self.page;
        let serial = self.reading.serial;
        let response = move |key, path, result| {
            if jump {
                Response::Jump(
                    Jump {
                        key,
                        serial,
                        page: origin,
                        path,
                        travel,
                        from_merge,
                        snapshot,
                    },
                    result,
                )
            } else {
                Response::File(key, result)
            }
        };
        let from_diff = line.is_some();
        let anchor = line
            .or_else(|| self.reading.tabs.anchor(&path))
            .filter(|_| travel.is_none());
        let restore = if let Some((_, offset)) = travel {
            offset
        } else if self.session.current().as_ref() == Some(&path) {
            self.session.offset()
        } else {
            self.reading.tabs.offset(&path)
        };
        let stash = if page == Page::Stashes {
            self.selected_stash.clone()
        } else {
            None
        };
        let target = self.review_target(page);
        if !jump {
            self.selected = Some(path.clone());
            self.editing_conflict = false;
            self.prepare_document();
            if self.loading_markdown() {
                self.status.clear();
            } else {
                self.status = tf!("正在加载 {}…", "Loading {}…", path.display());
            }
        }
        let tx = self.sender.clone();
        // If we left before the author lookup finished, let the worker fetch
        // the metadata again, still reusing the highlighted rows.
        let mut cached_rows = None;
        if self.page == Page::Compare
            && let Some(target) = &target
            && let Some(file) = self.comparison.take_file(&path, target)
        {
            if self.comparison.authors.iter().all(|name| !name.is_empty()) {
                let _ = tx.send(Response::File(key, Ok(file)));
                let _ = self.diff_ready.try_send(());
                cx.notify();
                return;
            }
            cached_rows = Some(file.rows);
        }
        // Restore from memory through the same request guard as file reads.
        // The draft stays parked until the response is actually accepted.
        if page == Page::Code
            && let Some(draft) = self.tools.drafts.get(&path)
        {
            let offset = match (from_diff, anchor, source.as_ref()) {
                (true, Some(a), Some(src)) => anchor_offset(src, &draft.text, a, true),
                _ => draft.cursor,
            };
            let mut file = FileContent {
                deleted: false,
                picture: None,
                rendered: draft.rendered.clone(),
                target: None,
                overview: Some(Arc::new(alula_view::Overview::from_text(&draft.text))),
                source,
                offset: Some(offset),
                text: draft.original.clone(),
                old_text: String::new(),
                raw_patch: vec![],
                rows: Arc::default(),
            };
            if let Some(fragment) = fragment {
                let text = draft.text.clone();
                let wake = self.diff_ready.clone();
                std::thread::spawn(move || {
                    let result = live_markdown::links::anchor(&text, &fragment).map(|offset| {
                        file.offset = Some(offset);
                        file
                    });
                    let _ = tx.send(response(key, path, result));
                    let _ = wake.try_send(());
                });
            } else {
                let _ = tx.send(response(key, path, Ok(file)));
            }
            cx.notify();
            return;
        }
        let format = media::Format::from(&self.settings);
        let preview_markdown = self
            .reading
            .tabs
            .markdown_modes
            .get(&path)
            .copied()
            .unwrap_or(self.settings.markdown_preview)
            && !from_diff
            && media::markdown(&path)
            && requested
                .as_ref()
                .is_none_or(|t| t.evidence == navigation::Evidence::File);
        let reader_bytes = self.reader_file_limit();
        let go_paths = sdk::overrides(&self.settings);
        let reader = (target.is_some() || stash.is_some()).then(|| self.review_reader(&root));
        let wake = (reader.is_some() || requested.is_some() || fragment.is_some())
            .then(|| self.diff_ready.clone());
        let trees = self
            .comparison
            .trees
            .as_ref()
            .filter(|trees| Some(trees.target()) == target.as_ref())
            .cloned();
        std::thread::spawn(move || {
            let mut metadata = None;
            let mut previewed = false;
            let result = (|| {
                if let Some(reader) = reader {
                    let repo = reader(token)?;
                    let (d, versions) = if let Some(stash) = stash {
                        let target = repo.stash_target(&stash, &path)?;
                        (repo.diff(&target, &path)?, target)
                    } else {
                        let target = target.unwrap();
                        let d = match trees {
                            Some(trees) => repo.diff_trees(&trees, &path)?,
                            None => repo.diff(&target, &path)?,
                        };
                        (d, target)
                    };
                    let exists = [d.old.is_some(), d.new.is_some()];
                    metadata = Some((repo, versions.clone(), exists));
                    let old = String::from_utf8(d.old.unwrap_or_default())
                        .map_err(|_| anyhow::anyhow!("Binary or non-UTF-8 file"))?;
                    let text = String::from_utf8(d.new.unwrap_or_default())
                        .map_err(|_| anyhow::anyhow!("Binary or non-UTF-8 file"))?;
                    let mut patch = d.patch;
                    let file = |old_text, text, raw_patch, rows| FileContent {
                        deleted: !exists[1] && exists[0],
                        picture: None,
                        rendered: None,
                        target: Some(versions.clone()),
                        overview: None,
                        source: None,
                        offset: None,
                        text,
                        old_text,
                        raw_patch,
                        rows,
                    };
                    let rows = match cached_rows {
                        Some(rows) => rows,
                        None => Arc::new(alula_code::progressive_project_diff(
                            (versions == DiffTarget::Working)
                                .then_some(alula_code::HighlightProject {
                                    root: &root,
                                    go_paths,
                                })
                                .as_ref(),
                            &path,
                            &old,
                            &text,
                            &cancelled,
                            |rows| {
                                let first = file(
                                    old.clone(),
                                    text.clone(),
                                    std::mem::take(&mut patch),
                                    Arc::new(rows.to_vec()),
                                );
                                previewed = true;
                                let _ = tx.send(Response::DiffPreview(key.clone(), first));
                                if let Some(wake) = &wake {
                                    let _ = wake.try_send(());
                                }
                            },
                        )?),
                    };
                    Ok(file(old, text, patch, rows))
                } else {
                    let source = match source {
                        Some(s) => s,
                        None => navigation::SourceId::project(&root, &path)?,
                    };
                    anyhow::ensure!(source.project_root() == root, tr("项目已切换"));
                    if media::supported(&path) {
                        return Ok(FileContent {
                            deleted: false,
                            picture: Some(media::load(&source, 1, false)?),
                            rendered: None,
                            source: Some(source),
                            target: None,
                            overview: None,
                            offset: Some(0),
                            text: String::new(),
                            old_text: String::new(),
                            raw_patch: vec![],
                            rows: Arc::default(),
                        });
                    }
                    let text = source.read(reader_bytes)?;
                    let offset = if let Some(fragment) = fragment {
                        Some(live_markdown::links::anchor(&text, &fragment)?)
                    } else if let Some(t) = requested {
                        if let Some(version) =
                            version.filter(|v| v.source == source && t.source == source)
                        {
                            Some(version.worktree_offset(&text, t.position)?)
                        } else {
                            anyhow::ensure!(
                                t.source == source && t.verify(&text),
                                tr("源码已修改，请重新查询")
                            );
                            t.position.offset(&text)
                        }
                    } else if let Some(a) = anchor {
                        Some(anchor_offset(&source, &text, a, from_diff))
                    } else {
                        Some(text.floor_char_boundary(restore.min(text.len())))
                    };
                    Ok(FileContent {
                        deleted: false,
                        picture: None,
                        rendered: preview_markdown.then(|| format.for_page(&text, page)),
                        target: None,
                        overview: Some(Arc::new(alula_view::Overview::from_text(&text))),
                        source: Some(source),
                        offset,
                        text,
                        old_text: String::new(),
                        raw_patch: vec![],
                        rows: Arc::default(),
                    })
                }
            })();
            let ok = result.is_ok();
            if previewed {
                // Cancellation after the preview must not send a second file
                // response or report a load failure in the next document.
                let Ok(file) = result else { return };
                let _ = tx.send(Response::DiffColors(key.clone(), file.rows));
            } else {
                let _ = tx.send(response(key.clone(), path.clone(), result));
            }
            if let Some(wake) = wake {
                let _ = wake.try_send(());
            }
            if ok && let Some((repo, versions, exists)) = metadata {
                let mut authors = repo
                    .file_authors(&versions, &path)
                    .unwrap_or_else(|_| [tr("作者未知").into(), tr("作者未知").into()]);
                for (author, present) in authors.iter_mut().zip(exists) {
                    if !present {
                        *author = tr("无此文件").into()
                    }
                }
                let _ = tx.send(Response::Authors(key, authors));
            }
        });
        cx.notify();
    }
    pub(super) fn set_blame_enabled(&mut self, enabled: bool) {
        self.tools.blame_enabled = enabled;
        if self.has_source_view()
            && let Some(path) = &self.selected
        {
            if enabled {
                self.reading.tabs.blame_tabs.insert(path.clone());
            } else {
                self.reading.tabs.blame_tabs.remove(path);
            }
        }
    }

    pub(super) fn restore_source_blame(&mut self, cx: &mut Context<Self>) {
        if !self.plain_folder
            && self.rendered.is_none()
            && self
                .selected
                .as_ref()
                .is_some_and(|path| self.reading.tabs.blame_tabs.contains(path))
        {
            self.tools.blame_enabled = true;
            self.refresh_blame(cx);
        }
    }

    pub(super) fn load_blame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.content_loaded
            || self.picture.is_some()
            || self.rendered.is_some()
            || self.selected.as_ref().is_none_or(|p| p.is_absolute())
            || self.editing_conflict
            || self.preview_left.is_some()
        {
            return;
        }
        if self.is_diff_view() {
            self.tools.blame_seq += 1;
            self.load_diff_authors(self.tools.blame_seq, cx);
            return;
        }
        self.set_blame_enabled(!self.tools.blame_enabled);
        if self.tools.blame_enabled {
            self.refresh_blame(cx);
        } else {
            self.tools.blame_seq += 1;
            self.hide_annotations(window, cx);
        }
        cx.notify();
    }

    pub(super) fn hide_annotations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tools.blame_cancel.cancel();
        let row = self.reader.read(cx).cursor_position().line;
        if self.annotations.take().is_some() && self.page != Page::Code {
            let lang = self.selected.as_deref().map(language).unwrap_or("text");
            let text = &self.content;
            self.reader.update(cx, |s, cx| {
                s.set_highlighter(lang, cx);
                s.set_value(text.clone(), window, cx);
                self.viewport.reveal(false, s, None);
                s.set_cursor_position(Position::new(row, 0), window, cx)
            });
            self.viewport.measure(false, text);
            if let Some(path) = &self.selected {
                self.source_tokens
                    .vue_snapshot(&self.reader, path, false, cx);
            }
        }
    }

    // Keep the toggle while a draft differs from the source. Never display
    // a previous version's line positions, including late replies from Git.
    pub(super) fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        if !self.tools.blame_enabled || self.tools.modified {
            return;
        }
        self.tools.blame_seq += 1;
        let seq = self.tools.blame_seq;
        let (Some(root), Some(path)) = (self.root.clone(), self.selected.clone()) else {
            return;
        };
        let reader = self.review_reader(&root);
        let key = self.session.key();
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        let text = self.content.clone();
        let revision = match self.page {
            Page::History => self.selected_commit.clone(),
            Page::Compare => match &self.active_compare {
                Some(DiffTarget::Between { new, .. }) => Some(new.clone()),
                _ => return,
            },
            _ => None,
        };
        self.tools.blame_row = self.reader.read(cx).cursor_position().line;
        self.tools.blame_cancel.cancel();
        self.tools.blame_cancel = CancellationToken::default();
        let token = self.tools.blame_cancel.clone();
        self.attribution = None;
        self.annotations = None;
        std::thread::spawn(move || {
            let result = reader(token.clone())
                .and_then(|repo| {
                    if revision.is_some() {
                        repo.blame(&path, revision.as_deref())
                    } else {
                        repo.blame_displayed(&path, text.as_bytes())
                    }
                })
                .map(gutter::AttributionRows::new);
            if !token.is_cancelled() {
                let _ = tx.send(Response::Blame(key, seq, result));
                let _ = wake.try_send(());
            }
        });
        cx.notify()
    }
    pub(super) fn can_travel(&self, backwards: bool) -> bool {
        !self.tools.saving
            && (self.session.destination(backwards).is_some()
                || (backwards && self.session.at_review_origin()))
    }
    pub(super) fn travel(&mut self, backwards: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Code {
            let forward = !backwards
                && !self.editing_conflict
                && matches!(self.page, Page::Changes | Page::History | Page::Compare);
            if forward {
                self.remember_git_tab();
            }
            self.nav(Page::Code, cx);
            if forward && self.page == Page::Code {
                self.session.mark_review_origin();
            }
            return;
        }
        if backwards && self.session.at_review_origin() {
            if self.drawers.git_return == Some(Page::Compare) {
                self.nav_with_review(Page::Compare, Some(w), cx);
            } else {
                self.open_git_tab(w, cx);
            }
            return;
        }
        let dirty = self.tools.saving || self.editing_conflict && self.unsaved_edits(cx);
        let destination = self.session.destination(backwards);
        if !dirty
            && self.content_loaded
            && !self.tools.modified
            && !self.editing_conflict
            && let Some(d) = destination
            && self.selected.as_ref() != Some(&d.path)
        {
            self.load_source_at(d.path.clone(), Load::Travel(backwards, d.offset), cx);
            return;
        }
        let keep_preview = destination.is_some_and(|d| d.keep_preview);
        self.remember_position(cx);
        match self.session.navigate(backwards, dirty) {
            Ok(Some(path))
                if self.selected.as_ref() == Some(&path)
                    && self.content_loaded
                    && self.picture.is_none()
                    && !self.tools.modified
                    && !self.editing_conflict =>
            {
                if !keep_preview {
                    self.rendered = None;
                }
                self.reveal_source_position(self.session.offset(), w, cx)
            }
            Ok(Some(path)) => {
                self.page = Page::Code;
                self.primary_page = Page::Code;
                self.load_source(path, cx)
            }
            Err(_) => self.warn_switch(tr("跳转"), cx),
            _ => {}
        }
    }
}
