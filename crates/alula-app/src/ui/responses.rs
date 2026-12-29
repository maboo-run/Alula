use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

impl Workspace {
    fn refresh_branch_views(&mut self, cx: &mut Context<Self>) {
        self.ref_menus = Default::default();
        if matches!(self.page, Page::Changes | Page::Stashes) && self.drawers.browsing {
            self.load_history(false, cx);
        } else if self.page != Page::History {
            self.timeline.scope = None;
        }
    }

    fn accept_snapshot(&mut self, snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        // A switch can keep the same commit, and a commit can keep the same branch.
        if self
            .snapshot
            .as_ref()
            .is_none_or(|old| old.branch != snapshot.branch)
        {
            self.stop_remote_check();
            self.remote_check_pending = self.settings.periodic_fetch_minutes > 0;
        }
        let new_tip = self
            .snapshot
            .as_ref()
            .is_some_and(|old| old.branch != snapshot.branch || head(old) != head(&snapshot));
        let refs_changed = self.snapshot.as_ref().is_some_and(|old| {
            old.refs
                .iter()
                .map(|r| (&r.name, &r.target))
                .ne(snapshot.refs.iter().map(|r| (&r.name, &r.target)))
        });
        if new_tip {
            self.attribution = None;
            if self.has_source_view() {
                self.refresh_blame(cx);
            }
        }
        self.sidebar_review
            .refresh(self.snapshot.as_ref(), &snapshot, new_tip);
        if let Some(old) = &self.snapshot
            && self.page == Page::Changes
            && self.content_loaded
            && !self.editing_conflict
            && let Some(path) = self.selected.as_ref()
            && (new_tip || !snapshot.same_change(old, path, self.staged))
        {
            self.refresh_selected = true;
        }
        let refresh_markers = new_tip
            || self
                .snapshot
                .as_ref()
                .is_none_or(|old| !old.same_local_changes(&snapshot));
        if refresh_markers {
            self.invalidate_project_results();
        }
        self.saved_merges.retain(|path, _| {
            !new_tip
                && snapshot
                    .changes
                    .iter()
                    .any(|c| c.conflicted() && &c.path == path)
        });
        if self.snapshot.is_none() {
            self.ref_menus = Default::default();
        }
        let previous = self.snapshot.as_ref().and_then(|s| {
            s.stashes
                .iter()
                .position(|e| Some(&e.id) == self.selected_stash.as_ref())
        });
        self.snapshot = Some(snapshot);
        self.sync_stashes(previous, window, cx);
        if refresh_markers && self.content_loaded {
            self.refresh_gutter_changes(cx);
        }
        if refs_changed || new_tip {
            self.refresh_branch_views(cx);
        }
        if std::mem::take(&mut self.sidebar_review.push_after_refresh) {
            self.start_transfer(Direction::Push, window, cx);
        }
    }

    pub(super) fn accept_file(
        &mut self,
        key: RequestKey,
        file: FileContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        debug_assert!(self.session.accepts(&key));
        self.status = if self.page == Page::Code {
            String::new()
        } else if file.deleted {
            tf!(
                "已删除 · −{} 行",
                "Deleted · Lines: −{}",
                file.old_text.lines().count()
            )
        } else {
            tf!("{} 行", "Lines: {}", file.text.lines().count())
        };
        if let (Some(source), Some(path)) = (file.source, self.selected.clone()) {
            if source.git_path().is_none() {
                self.status = tr("只读依赖").into()
            }
            self.reading.sources.insert(path.clone(), source);
            self.reading.tabs.open(&path, self.reading.tab_mode);
            self.trim_tabs(&path);
            if let Some(index) = self.reading.tabs.paths().iter().position(|p| p == &path) {
                self.file_tabs_scroll.scroll_to_item(index);
            }
            if self.settings.tree_auto_reveal
                && self.reading.tab_mode == TabOpen::Keep
                && !path.is_absolute()
            {
                self.locate_selected(cx);
            }
        }
        if let Some(offset) = file.offset {
            if offset > 0 || self.reading.tab_mode == TabOpen::Keep {
                self.motion.locate(None);
            }
            self.session
                .jump(self.selected.clone().unwrap(), Some(offset));
        }
        self.original = if self.selected_conflict() {
            file.text.clone()
        } else {
            String::new()
        };
        self.reading.overview = file.overview;
        self.content = file.text;
        self.content_loaded = true;
        self.picture = file.picture;
        self.rendered = file.rendered;
        if self.picture.is_some() {
            self.status.clear();
            self.file_find_visible = false;
        }
        self.raw_patch = file.raw_patch;
        self.old_text = file.old_text;
        self.set_rows(file.rows);
        self.display.target = file.target;
        self.display.deleted = file.deleted;
        self.focus_history_line();
        self.restore_history_block();
        self.restore_comparison(cx);
        // The diff already owns styled rows. Only build an editor document for a visible reader.
        let draft = self
            .selected
            .as_ref()
            .filter(|_| self.page == Page::Code)
            .and_then(|path| self.tools.drafts.remove(path));
        let text = if let Some(draft) = draft {
            self.tools.restoring_draft = true;
            self.tools.modified = true;
            self.tools.editing = true;
            draft.text
        } else if self.is_diff_view() {
            String::new()
        } else {
            self.content.clone()
        };
        let language = self
            .selected
            .as_ref()
            .map(|p| language(p))
            .unwrap_or("text");
        self.viewport.measure(false, &text);
        let saved = self
            .selected
            .as_ref()
            .filter(|_| self.page == Page::Code && self.rendered.is_none())
            .and_then(|p| self.reading.tabs.scroll.get(p))
            .copied();
        if let Some((x, _)) = saved.filter(|_| !self.reader_wrapped(false)) {
            self.viewport.x[0].set(x);
        }
        self.reader.update(cx, |s, cx| {
            s.set_highlighter(language, cx);
            let pos = file
                .offset
                .filter(|o| *o > 0)
                .map(|o| reading::cursor(&text, o));
            s.reset_history();
            s.set_value(text, window, cx);
            if self.page == Page::Code && self.rendered.is_none() && file.offset.is_some() {
                self.viewport.reveal(false, s, saved.map(|(_, y)| px(y)));
            }
            if let Some(pos) = pos {
                s.set_cursor_position(pos, window, cx)
            }
        });
        if self.page == Page::Code && self.picture.is_none() {
            self.refresh_code_tokens(false, cx);
            self.schedule_preload(cx);
            self.poll_disk(cx);
            self.refresh_outline();
            self.refresh_folds(cx);
            self.refresh_gutter_changes(cx);
            self.restore_source_blame(cx);
        } else if let Some(path) = &self.selected {
            self.source_tokens
                .vue_snapshot(&self.reader, path, false, cx);
        }
    }

    pub(super) fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for browser in &self.ssh {
            browser.update(cx, |b, cx| b.poll(window, cx));
        }
        if self.overlay == Overlay::Projects && self.ssh_modal_active(cx) {
            self.close_overlay(window, cx);
        }
        self.poll_updates(cx);
        self.poll_assistance(window, cx);
        self.poll_external_opens(window, cx);
        self.poll_merge_authors();
        self.poll_outline(cx);
        self.poll_disk(cx);
        if self.page == Page::Code
            && self.overlay == Overlay::None
            && self.dialog == Dialog::None
            && !self.busy
            && !self.tools.save_prompt
            && self.tools.modified
            && self.settings.auto_save_seconds > 0
            && self.tools.last_edit.is_some_and(|t| {
                t.elapsed() >= Duration::from_secs(self.settings.auto_save_seconds as u64)
            })
        {
            self.tools.last_edit = None;
            self.save_source(false, cx);
        }
        for image in self.retired_images.drain(..) {
            cx.drop_image(image, Some(window));
        }
        if !self.secondary_reader() && self.preview.read(cx).text().len() > 0 {
            self.preview_tokens = Default::default();
            // Clearing the text retains token capacity and shaped lines in the editor.
            self.preview = Self::new_preview(window, cx);
        }
        let mut changed = self
            .server
            .as_ref()
            .is_some_and(|s| s.release_idle(Duration::from_secs(180)));
        let phase = self.server.as_ref().map(|s| s.report().phase);
        if self.reading.server_phase != phase {
            self.reading.server_phase = phase;
            changed = true;
        }
        let now = cx.background_executor().now();
        changed |= self.poll_navigation(now, window, cx);
        self.expire_search_query(now, window, cx);
        // Debounce allocation bursts. Leave the live index, result page,
        // preview and editing state intact.
        if self.release_memory_at.is_some_and(|at| now >= at)
            && !self.busy
            && !self.lookup.loading
            && self.lookup.pending_preview.is_none()
        {
            self.release_memory_at = None;
            self.lookup.cache = None;
            cx.background_executor()
                .spawn(async { alula_platform::release_unused_memory() })
                .detach();
        }
        let notice_until = self.reading.notice.as_ref().map(|n| n.until);
        let toast_until = self.toast.as_ref().map(|t| t.0);
        let merge_until = self.merge.as_ref().and_then(|d| d.complete_until);
        if !self.settings.reduced_motion
            && [notice_until, toast_until, merge_until]
                .into_iter()
                .flatten()
                .any(|end| end.saturating_duration_since(now) < Duration::from_millis(200))
        {
            changed = true;
        }
        if toast_until.is_some_and(|until| now >= until) {
            self.toast = None;
            changed = true;
        }
        if notice_until.is_some_and(|until| now >= until) {
            self.reading.notice = None;
            changed = true;
        }
        // A detached reader still belongs to the previous project while a new one opens.
        if self.reader_events.is_some()
            && self.selected.is_none()
            && !self.content_loaded
            && self.reader.read(cx).text().len() > 0
        {
            self.reader.update(cx, |reader, cx| {
                reader.set_highlighter("text", cx);
                reader.set_value("", window, cx);
            });
        }
        if let Some(d) = self.merge.as_mut()
            && d.complete_until
                .is_some_and(|until| cx.background_executor().now() >= until)
        {
            d.complete_until = None;
            changed = true;
        }
        // Settings covers the review. Resume its replies only in the originating
        // page, where the normal repository and request guards still apply.
        let pending = if self.page == Page::Settings {
            Vec::new()
        } else {
            std::mem::take(&mut self.pending_reviews)
        };
        let mut pending = pending.into_iter();
        while let Some(response) = pending.next().or_else(|| self.receiver.try_recv().ok()) {
            if self.page == Page::Settings
                && matches!(
                    &response,
                    Response::History(..)
                        | Response::Files(..)
                        | Response::StashFiles(..)
                        | Response::DiffBlame(..)
                        | Response::DiffPreview(..)
                        | Response::DiffColors(..)
                        | Response::File(..)
                )
            {
                self.pending_reviews.push(response);
                continue;
            }
            changed = true;
            match response {
                Response::SourceReview(key, cancel, result)
                    if self.session.accepts(&key)
                        && self.overlay == Overlay::SourceReview
                        && self
                            .tools
                            .review
                            .as_ref()
                            .is_some_and(|r| Arc::ptr_eq(&r.cancel, &cancel)) =>
                {
                    self.finish_source_review(result, window, cx)
                }
                Response::Authors(key, authors) if self.session.accepts(&key) => {
                    self.comparison.authors = authors
                }
                Response::GoMarkers(key, token, markers)
                    if self.session.accepts(&key)
                        && Arc::ptr_eq(&token, &self.drawers.go_token)
                        && self.go_gutter() =>
                {
                    self.drawers.go_markers = markers;
                }
                Response::Outline(key, token, result)
                    if self.session.accepts(&key)
                        && Arc::ptr_eq(&token, &self.drawers.outline_token)
                        && !token.load(Ordering::Relaxed) =>
                {
                    self.accept_outline(result, window, cx);
                }
                Response::VerifiedTarget(key, seq, cursor, result)
                    if self.session.accepts(&key)
                        && self.reading.serial == seq
                        && cursor.is_none_or(|at| self.reader.read(cx).cursor() == at) =>
                {
                    match result {
                        Ok(t) if self.can_reuse_source(&t) => {
                            self.jump_in_source(&t, false, window, cx);
                        }
                        Ok(t) => self.load_target(t, cx),
                        Err(e) => self.status = e.to_string(),
                    }
                }
                Response::Containing(g, seq, result)
                    if g == self.repo_generation && self.overlay == Overlay::Containing =>
                {
                    if let Some(lookup) = &mut self.timeline.containing
                        && lookup.request == seq
                    {
                        lookup.result = Some(result);
                    }
                }
                Response::BranchLocation(g, seq, name, result)
                    if g == self.repo_generation
                        && seq == self.branch_request
                        && self.overlay == Overlay::Branches =>
                {
                    match result {
                        Ok(Some(path)) => self.request_open(path, window, cx),
                        Ok(None) => self.confirm_switch(name, window, cx),
                        Err(e) => {
                            self.close_overlay(window, cx);
                            self.status = tf!("无法打开工作树 · {e}", "Can’t open worktree · {e}");
                        }
                    }
                }
                Response::Worktrees(g, seq, result)
                    if self.repo_generation == g
                        && self.branch_request == seq
                        && self.overlay == Overlay::Worktrees =>
                {
                    match result {
                        Ok((list, refs)) => {
                            self.worktrees = list;
                            self.tree_refs = refs;
                            self.refresh_picker(cx);
                        }
                        Err(e) => self.tree_error = Some(e.to_string()),
                    }
                }
                Response::Open(g, background, result) if g == self.repo_generation => {
                    let automatic = background.is_some();
                    if let Some(token) = background {
                        if token.is_cancelled() {
                            continue;
                        }
                        self.automatic_refresh = None;
                    } else {
                        self.busy = false;
                    }
                    match result {
                        Ok(repository::ProjectFiles {
                            root: canonical,
                            repo,
                            snapshot,
                            files,
                            folders,
                        }) => {
                            let first = !self.project_ready();
                            let start_index = self.snapshot.is_none() && snapshot.is_some();
                            self.root = Some(canonical.clone());
                            self.review_repo = repo;
                            self.plain_folder = snapshot.is_none();
                            if !automatic
                                || start_index
                                || (self.plain_folder && self.snapshot.is_some())
                            {
                                self.status = match &snapshot {
                                    Some(s) => tf!(
                                        "{} · {} 个文件 · {} 个修改",
                                        "{} · Files: {} · Changes: {}",
                                        s.branch,
                                        files.len(),
                                        s.changes.len()
                                    ),
                                    None => tf!(
                                        "普通文件夹 · {} 个文件",
                                        "Folder · Files: {}",
                                        files.len()
                                    ),
                                };
                            }
                            if let Some(snapshot) = snapshot {
                                self.accept_snapshot(snapshot, window, cx);
                            } else if self.snapshot.take().is_some() {
                                self.clear_index();
                                self.index_generation += 1;
                                self.annotations = None;
                                self.reading.tabs.blame_tabs.clear();
                                self.tools.blame_enabled = false;
                                self.tools.blame_cancel.cancel();
                                self.tools.blame_seq += 1;
                                self.comparison = Default::default();
                                if self.page == Page::Settings {
                                    self.settings_return_page = Page::Code;
                                } else if self.page != Page::Code {
                                    self.nav(Page::Code, cx);
                                }
                            }
                            let files_changed = first || self.files != files;
                            let folders_changed = *self.tree_info.folders != folders;
                            if folders_changed {
                                self.tree_info.folders = Arc::new(folders);
                            }
                            if files_changed {
                                self.invalidate_project_results();
                                self.files = files;
                            }
                            if files_changed || self.text_index.is_none() {
                                self.refresh_text_index();
                                if files_changed {
                                    self.release_memory_at = Some(now + Duration::from_secs(20));
                                }
                            }

                            if first && !automatic {
                                if self.record_on_open {
                                    self.settings.record_project(canonical.clone());
                                    self.save_settings();
                                }
                                self.restore_project(canonical, window, cx);
                                let files = std::mem::take(&mut self.pending_files);
                                if !files.is_empty() {
                                    self.open_local_files(files, cx);
                                }
                            }
                            // A reopened tab can finish searching its cached file list
                            // before refresh. Leave existing previews and debounce alone.
                            if files_changed
                                && self.overlay == Overlay::Search
                                && self.search_hits.is_empty()
                                && (self.lookup.loading || self.lookup.highlight.is_some())
                            {
                                let confirm = self.lookup.loading && self.lookup.open_when_ready;
                                self.search(cx);
                                self.lookup.open_when_ready = confirm;
                            }
                            if files_changed
                                || folders_changed
                                || !automatic
                                || !self.tree_scan_pending()
                            {
                                self.refresh_tree_info(cx);
                            }
                            if files_changed || folders_changed {
                                self.rebuild_tree(cx);
                                if files_changed && !first {
                                    self.refresh_go_markers();
                                }
                            }
                            if start_index {
                                self.start_index();
                            }
                            if self.refresh_selected {
                                self.refresh_selected = false;
                                if self.page == Page::Changes {
                                    self.select_change(cx)
                                } else if matches!(
                                    self.page,
                                    Page::Code | Page::History | Page::Compare | Page::Stashes
                                ) && let Some(p) = self.selected.clone()
                                {
                                    self.select_file(p, cx)
                                }
                            }
                        }
                        Err(e) => {
                            self.sidebar_review.push_after_refresh = false;
                            self.status = e.to_string();
                            if !self.project_ready() && self.overlay == Overlay::Search {
                                self.clear_search();
                                self.lookup.error = Some(self.status.clone());
                            }
                        }
                    }
                }
                Response::SnippetColors(key, seq, colors)
                    if self.session.accepts(&key)
                        && self.reading.serial == seq
                        && self.reading.candidates.is_some() =>
                {
                    self.reading.candidate_colors = colors;
                }
                Response::Navigation {
                    key,
                    seq,
                    preview,
                    offset,
                    cached,
                    result,
                } if self.session.accepts(&key)
                    && self.reading.serial == seq
                    && self.navigation_current(preview, offset, cx) =>
                {
                    // A snapshot or index update can retire a cached reply
                    // already queued for this still-current editor position.
                    if let Some((intent, token)) = &cached
                        && token.load(Ordering::Relaxed)
                    {
                        self.reading.progress = None;
                        self.navigate_symbol(*intent, cx);
                    } else {
                        self.navigation_result(result, cached.is_some(), window, cx);
                    }
                }
                Response::Picture(key, result)
                    if self.session.accepts(&key) && self.picture.is_some() =>
                {
                    match result {
                        Ok(pic) => {
                            if let Some(old) = self.picture.replace(pic) {
                                cx.drop_image(old.image, Some(window));
                            }
                        }
                        Err(e) => {
                            if let Some(pic) = &mut self.picture {
                                pic.loading = false;
                            }
                            self.status = e.to_string();
                        }
                    }
                }
                Response::PreviewPicture(g, seq, result)
                    if self.repo_generation == g
                        && seq == self.reading.preview_generation
                        && self.secondary_reader() =>
                {
                    self.lookup.pending_preview = None;
                    match result {
                        Ok(pic) => {
                            self.preview_picture = Some(pic);
                            if self.lookup.open_when_ready {
                                self.confirm_preview(cx);
                            }
                        }
                        Err(e) => self.status = e.to_string(),
                    }
                }
                Response::Preview(g, seq, result)
                    if g == self.repo_generation
                        && seq == self.reading.preview_generation
                        && self.secondary_reader() =>
                {
                    self.lookup.pending_preview = None;
                    match result {
                        Ok((target, text, rendered)) => {
                            self.lookup.markdown = rendered;
                            let pos =
                                reading::cursor(&text, target.position.offset(&text).unwrap_or(0));
                            let reuse = self.reading.preview.as_ref().is_some_and(|p| {
                                p.source == target.source && p.revision == target.revision
                            });
                            if !reuse {
                                self.viewport.measure(true, &text);
                            }
                            let lang = language(target.source.path());
                            let focused = [&self.query, &self.search_scope]
                                .into_iter()
                                .find(|input| input.read(cx).focus_handle(cx).is_focused(window))
                                .cloned();
                            self.preview.update(cx, |s, cx| {
                                if !reuse {
                                    s.set_highlighter(lang, cx);
                                    s.set_value(text, window, cx);
                                }
                                self.viewport.reveal(true, s, reuse.then(|| s.scroll_top()));
                                s.set_cursor_position(pos, window, cx)
                            });
                            if self.lookup.review.is_some() {
                                self.preview.update(cx, |r, cx| r.focus(window, cx));
                            } else if let Some(input) = focused {
                                input.update(cx, |s, cx| s.focus(window, cx))
                            }
                            if !reuse {
                                self.preview_tokens.refresh(
                                    &self.preview,
                                    &target.source,
                                    &self.settings,
                                    self.lookup.review.is_some(),
                                    false,
                                    cx,
                                );
                            }
                            self.preview_ready(target, cx);
                        }
                        Err(_) if self.lookup.reused => {
                            // Never open a different result on a stale Return.
                            self.recent_search = None;
                            self.search(cx);
                        }
                        Err(e) => {
                            self.reading.preview = None;
                            self.recent_search = None;
                            self.status = e.to_string();
                        }
                    }
                }
                Response::Jump(jump, result) if jump.current(self) => match result {
                    Ok(file) => self.accept_jump(jump, file, window, cx),
                    Err(e) => self.status = e.to_string(),
                },
                Response::DiffPreview(key, file) if self.session.accepts(&key) => {
                    self.accept_file(key, file, window, cx);
                    self.display.coloring = true;
                }
                Response::DiffColors(key, rows)
                    if self.session.accepts(&key) && self.display.coloring =>
                {
                    // Geometry, selected hunks, scroll and drag belong to the
                    // first paint. Only the token spans changed.
                    self.rows = rows;
                    self.display.coloring = false;
                }
                Response::File(key, result) if self.session.accepts(&key) => match result {
                    Ok(file) => self.accept_file(key, file, window, cx),
                    Err(e) => {
                        self.status = e.to_string();
                        self.load_error = Some(self.status.clone());
                        self.content_loaded = false;
                    }
                },
                Response::Attribution(key, record) => self.accept_attribution(key, record, cx),
                Response::Transfer(g, seq, result)
                    if g == self.repo_generation
                        && self.overlay == Overlay::Transfer
                        && seq == self.remote.serial =>
                {
                    self.transfer_reply(result, cx);
                }
                Response::History(g, seq, result, append)
                    if g == self.repo_generation
                        && seq == self.history_generation
                        && self.history_visible() =>
                {
                    self.history_loading = false;
                    match result {
                        Ok((scope, commits)) => {
                            self.timeline.scope = Some(scope);
                            self.timeline.extend(commits.iter().take(80));
                            self.history_more = commits.len() > 80;
                            self.history.extend(commits.into_iter().take(80));
                            self.status =
                                tf!("已加载 {} 条提交", "Commits loaded: {}", self.history.len());
                            if !append && self.page == Page::History {
                                self.selected_commit = self
                                    .drawers
                                    .saved_commit
                                    .take()
                                    .filter(|id| self.history.iter().any(|c| &c.id == id))
                                    .or_else(|| self.history.first().map(|c| c.id.clone()));
                                self.load_changed_files(cx);
                            }
                        }
                        Err(e) => {
                            self.drawers.history_error = true;
                            self.history_more = false;
                            self.status = e.to_string();
                        }
                    }
                }
                Response::Search(g, q, result)
                    if g == self.repo_generation && q == self.search_generation =>
                {
                    self.accept_search(result, cx);
                }
                Response::RemoteCheck(g, token, result)
                    if g == self.repo_generation && !token.is_cancelled() =>
                {
                    self.remote_check = None;
                    match result {
                        Ok(Some(tracking)) => {
                            if let Some(snapshot) = &mut self.snapshot
                                && snapshot.apply_tracking(tracking)
                            {
                                // Discard a local snapshot that may still contain the old tip.
                                self.stop_automatic_refresh();
                                self.push_git_log(tr("已更新上游提交数").into());
                                self.refresh_branch_views(cx);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => self.push_git_log(tf!(
                            "定时检查远端失败 · {error}",
                            "Scheduled remote check failed · {error}"
                        )),
                    }
                }
                Response::Operation(g, label, kind, result) if g == self.repo_generation => {
                    self.busy = false;
                    let succeeded = result.is_ok();
                    if let Some(push) = self.sidebar_review.committing.take()
                        && succeeded
                    {
                        self.composer
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        self.sidebar_review.clear_selection();
                        self.sidebar_review.push_after_refresh = push;
                    }
                    if succeeded && kind == OperationKind::SaveMerge {
                        if let (Some(path), Some(draft)) =
                            (self.selected.clone(), self.merge.take())
                        {
                            self.saved_merges.insert(path, draft);
                        }
                        self.editing_conflict = false;
                    }
                    let msg = match result {
                        Ok(()) => tf!("✓ {label}完成", "✓ {label} complete"),
                        Err(e) => tf!("{label}失败 · {e}", "{label} failed · {e}"),
                    };
                    match kind {
                        OperationKind::SaveStash if succeeded => self.reveal_stash = true,
                        OperationKind::Worktree(removed) => {
                            if succeeded {
                                if let Some(path) = removed {
                                    self.settings.recent_projects.retain(|p| p != &path);
                                    self.close_project(&path, window, cx);
                                }
                                self.tree_error = None;
                                self.tree_form = None;
                                if self.overlay == Overlay::Worktrees {
                                    self.focus.focus(window);
                                    self.reload_worktrees();
                                }
                            } else if self.overlay == Overlay::Worktrees {
                                self.tree_error = Some(msg.clone());
                            }
                        }
                        OperationKind::Push(serial) => {
                            self.finish_push(
                                serial,
                                (!succeeded).then_some(msg.as_str()),
                                window,
                                cx,
                            );
                        }
                        OperationKind::CommitDialog(dialog) if self.dialog == dialog => {
                            if succeeded {
                                self.close_dialog(window, cx);
                                self.overlay = Overlay::None;
                                self.focus.focus(window);
                            } else {
                                self.tools.creation_error = Some(msg.clone());
                            }
                        }
                        _ => {}
                    }
                    if succeeded {
                        self.toast(tf!("{label}完成", "{label} complete"), cx);
                    }
                    self.record_git_result(msg, succeeded);
                    self.refresh_selected = self.page != Page::Stashes && !self.unsaved_edits(cx);
                    self.start_index();
                    self.refresh(cx);
                }
                Response::MergeAuthors(key, reply) if self.session.accepts(&key) => {
                    if let Some(d) = &mut self.merge
                        && let Some(error) = d.authors.accept(reply, d.session.document())
                    {
                        self.status = error;
                    }
                }
                Response::DiffBlame(key, seq, result)
                    if self.session.accepts(&key) && self.tools.blame_seq == seq =>
                {
                    self.display.loading = false;
                    match result {
                        Ok(authors) => {
                            self.status = authors.status();
                            self.display.authors = Some(authors);
                            if let Some((left, number)) = self.display.pending_history.take() {
                                self.line_history(left, number, window, cx);
                            }
                        }
                        Err(e) => {
                            self.display.pending_history = None;
                            self.status =
                                tf!("无法显示逐行作者 · {e}", "Can’t show Git blame · {e}");
                        }
                    }
                }
                Response::Blame(key, seq, result)
                    if self.session.accepts(&key)
                        && self.tools.blame_seq == seq
                        && self.tools.blame_enabled
                        && !self.tools.modified =>
                {
                    match result {
                        Ok(rows) => {
                            if !self.has_source_view() {
                                let row = self.tools.blame_row;
                                let lang = self.selected.as_deref().map(language).unwrap_or("text");
                                self.reader.update(cx, |s, cx| {
                                    s.set_highlighter(lang, cx);
                                    s.set_value(self.content.clone(), window, cx);
                                    self.viewport.reveal(false, s, None);
                                    s.set_cursor_position(Position::new(row, 0), window, cx)
                                });
                                self.viewport.measure(false, &self.content);
                                if let Some(path) = &self.selected {
                                    self.source_tokens
                                        .vue_snapshot(&self.reader, path, false, cx);
                                }
                            }
                            self.annotations = Some(Arc::new(rows));
                            self.load_personal_blame(cx);
                        }
                        Err(e) => {
                            self.set_blame_enabled(false);
                            self.status =
                                tf!("无法显示逐行作者 · {e}", "Can’t show Git blame · {e}");
                        }
                    }
                }
                Response::Indexed(g, q, automatic, result)
                    if g == self.repo_generation && q == self.index_generation =>
                {
                    self.last_index = Instant::now();
                    self.indexing = false;
                    let first_ready = !self.index_ready;
                    self.index_ready = result.is_ok();
                    if result
                        .as_ref()
                        .is_ok_and(|n| first_ready || *n > 0 || !automatic)
                    {
                        self.refresh_go_markers();
                    }
                    if result.as_ref().is_ok_and(|n| *n > 0) {
                        self.invalidate_project_results();
                    }
                    if self.overlay != Overlay::Search && (!automatic || result.is_err()) {
                        self.status = match result {
                            Ok(count) => tf!(
                                "符号索引已就绪 · 更新 {count} 个文件",
                                "Symbol index ready · Files updated: {count}"
                            ),
                            Err(e) => e.to_string(),
                        };
                    }
                }
                Response::Files(g, q, page, result)
                    if g == self.repo_generation
                        && q == self.listing_generation
                        && page == self.page =>
                {
                    self.comparison.loading = false;
                    let preferred = if page == Page::Compare {
                        self.comparison.preferred.take()
                    } else {
                        None
                    };
                    match result {
                        Ok(files) => {
                            self.active_compare = Some(files.target);
                            self.comparison.summary = files.summary;
                            self.comparison.trees = files.trees;
                            self.compared_files = files.paths;
                            if let Some(path) = self
                                .resume_comparison(cx)
                                .or_else(|| self.resume_history_path(cx))
                            {
                                self.select_file(path, cx);
                                continue;
                            }
                            self.expand_tree(true, cx);
                            if let Some(p) = self
                                .history_path()
                                .or(preferred)
                                .filter(|p| {
                                    self.comparison.tree.iter().any(|entry| entry.path == *p)
                                })
                                .or_else(|| {
                                    self.comparison
                                        .tree
                                        .iter()
                                        .find(|e| !e.directory)
                                        .map(|e| e.path.clone())
                                })
                            {
                                if let Some(i) =
                                    self.comparison.tree.iter().position(|e| e.path == p)
                                {
                                    self.review_scroll.scroll_to_item(i, ScrollStrategy::Center);
                                }
                                self.select_file(p, cx)
                            } else {
                                self.selected = None;
                                self.unload_document();
                                self.status = tr("没有变更文件").into();
                            }
                        }
                        Err(e) => {
                            self.comparison.error = Some(e.to_string());
                            self.status = e.to_string()
                        }
                    }
                }
                Response::StashFiles(g, listing, id, result)
                    if g == self.repo_generation
                        && listing == self.listing_generation
                        && self.selected_stash.as_ref() == Some(&id)
                        && self.page == Page::Stashes =>
                {
                    self.comparison.loading = false;
                    match result {
                        Ok(files) => {
                            self.compared_files = files;
                            self.expand_tree(true, cx);
                            if let Some((i, entry)) = self
                                .comparison
                                .tree
                                .iter()
                                .enumerate()
                                .filter(|(_, e)| !e.directory)
                                .min_by_key(|(_, e)| {
                                    Some(&e.path) != self.drawers.stash_path.as_ref()
                                })
                            {
                                self.drawers
                                    .stash_files_scroll
                                    .scroll_to_item(i, ScrollStrategy::Center);
                                self.select_file(entry.path.clone(), cx)
                            }
                        }
                        Err(e) => {
                            self.comparison.error = Some(e.to_string());
                            self.status = e.to_string()
                        }
                    }
                }
                Response::Conflict(key, result) if self.session.accepts(&key) => match result {
                    Ok(v) => self.start_merge(v, window, cx),
                    Err(e) => self.record_git_result(
                        tf!("读取冲突失败 · {e}", "Failed to load conflicts · {e}"),
                        false,
                    ),
                },
                _ => {}
            }
        }
        self.poll_remote_check();
        if self.root.is_some()
            && !self.busy
            && !self.editing_conflict
            && self.overlay == Overlay::None
            && self.dialog == Dialog::None
            && self.tools.menu.is_none()
            && !self.tools.editing
            && self.settings.refresh_seconds > 0
            && self.last_refresh.elapsed()
                > Duration::from_secs(self.settings.refresh_seconds as u64)
        {
            self.read_snapshot(self.project_ready(), cx)
        }
        if self.root.is_some()
            && self.index_ready
            && !self.indexing
            && self.last_index.elapsed() > Duration::from_secs(30)
        {
            self.update_index(true);
        }
        self.poll_attribution(cx);
        if changed {
            cx.notify()
        }
    }
}

pub(super) fn head(s: &Snapshot) -> Option<&str> {
    s.refs
        .iter()
        .find(|r| {
            r.kind == alula_core::RefKind::Local
                && r.name.strip_prefix("refs/heads/").unwrap_or(&r.name) == s.branch
        })
        .map(|r| r.target.as_str())
}
