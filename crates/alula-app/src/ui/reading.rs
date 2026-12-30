use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use navigation::{Intent, Resolution, SourceId, Target};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Reading {
    pub overview: Option<Arc<alula_view::Overview>>,
    pub hover: Option<symbol_hover::Hover>,
    pub sources: HashMap<PathBuf, SourceId>,
    pub tabs: crate::tabs::Tabs,
    pub tab_layout: std::rc::Rc<std::cell::Cell<Option<tabs::ActiveTabLayout>>>,
    pub markdown_unwrapped: bool,
    pub tab_mode: TabOpen,
    pub tree_scroll: UniformListScrollHandle,
    pub tree_filter: SharedString,
    pub bookmarks: bool,
    pub notice: Option<navigation_feedback::Notice>,
    pub progress: Option<navigation_feedback::Progress>,
    pub route: Option<navigation_feedback::Route>,
    pub jumps: navigation_cache::Jumps,
    pub preload: Option<gpui::Task<()>>,
    pub server_phase: Option<navigation::lsp::Phase>,
    pub pending: Option<Target>,
    pub review: Option<review_code::Snapshot>,
    pub candidates: Option<Resolution>,
    pub candidate_rows: Vec<usize>,
    pub candidate_colors: Vec<Vec<alula_code::Highlight>>,
    pub bounds: [std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>; 2],
    pressed: Option<Press>,
    last_cursor_key: Option<(usize, Instant)>,
    pub mouse_anchor: Option<Point<Pixels>>,
    pub anchor: [f32; 3],
    pub picked: usize,
    pub serial: u64,
    pub cancel: Arc<AtomicBool>,
    pub preview: Option<Target>,
    pub preview_generation: u64,
    pub hit: usize,
    pub search_closed_at: Option<Instant>,
    pub search_scroll: UniformListScrollHandle,
    pub target_scroll: UniformListScrollHandle,
}
impl Reading {
    pub fn invalidate(&mut self) {
        self.hover = None;
        self.preload = None;
        self.notice = None;
        self.progress = None;
        self.serial += 1;
        self.cancel.store(true, Ordering::Relaxed);
        self.candidates = None;
        self.candidate_rows.clear();
        self.candidate_colors.clear();
        self.mouse_anchor = None;
        self.pressed = None;
        self.last_cursor_key = None;
        self.pending = None;
        self.review = None;
    }
}
pub(super) fn select_line(input: &Entity<InputState>, w: &mut Window, cx: &mut App) {
    input.update(cx, |r, cx| {
        let line = r.cursor_position().line;
        r.set_cursor_position(Position::new(line, 0), w, cx);
    });
    w.dispatch_action(Box::new(gpui_component::input::SelectToEndOfLine), cx);
}
pub(super) fn cursor(text: &str, offset: usize) -> Position {
    let offset = offset.min(text.len());
    let before = &text[..text.floor_char_boundary(offset)];
    Position::new(
        before.bytes().filter(|b| *b == b'\n').count() as u32,
        before.rsplit('\n').next().unwrap_or("").chars().count() as u32,
    )
}
struct Press {
    start: Point<Pixels>,
    click: Option<Intent>,
    force: Option<Intent>,
    origin: Option<usize>,
}
#[cfg(test)]
thread_local! { pub(super) static DEEP_PRESS: std::cell::Cell<bool> = const {std::cell::Cell::new(false)}; }
#[cfg(not(test))]
pub(super) use alula_platform::desktop::{arm_pressure, take_pressure};
#[cfg(test)]
pub(super) fn arm_pressure() {}
#[cfg(test)]
pub(super) fn take_pressure() -> bool {
    DEEP_PRESS.with(|v| v.replace(false))
}
pub(super) fn mouse_gesture(m: Modifiers) -> Option<String> {
    pointer_gesture(m, false)
}
pub(super) fn pointer_gesture(m: Modifiers, force: bool) -> Option<String> {
    crate::shortcuts::capture(&Keystroke {
        modifiers: m,
        key: if force { "force-click" } else { "mouse-left" }.into(),
        key_char: None,
    })
}
impl Workspace {
    pub(super) fn reader_file_limit(&self) -> usize {
        // Lowering the LSP budget must not prevent reading ordinary sources.
        navigation::lsp::file_bytes(self.settings.lsp_file_mib.max(8))
    }

    // Draft offsets belong to a separate buffer.
    fn tracks_source_cursor(&self) -> bool {
        self.page == Page::Code
            && self.content_loaded
            && !self.editing_conflict
            && !self.tools.modified
    }

    pub(super) fn record_reader_move(
        &mut self,
        preview: bool,
        from: usize,
        cx: &mut Context<Self>,
    ) {
        self.reading.last_cursor_key = None;
        if preview {
            self.record_preview_move(from, cx);
        } else if self.tracks_source_cursor() {
            self.session
                .record_cursor_move(from, self.reader.read(cx).cursor());
            cx.notify();
        }
    }

    // Shortcuts run before Input handles movement. Read the resulting caret
    // after dispatch so wrapped lines and word boundaries stay Input's job.
    pub(super) fn track_cursor_key(&mut self, key: &Keystroke, w: &Window, cx: &mut Context<Self>) {
        let last = self.reading.last_cursor_key.take();
        if key.modifiers.shift
            || !matches!(
                key.key.as_str(),
                "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown"
            )
        {
            return;
        }
        let preview = self.secondary_reader();
        let input = (if preview { &self.preview } else { &self.reader }).read(cx);
        if !input.focus_handle(cx).is_focused(w) || (!preview && !self.tracks_source_cursor()) {
            return;
        }
        let from = input.cursor();
        let serial = self.reading.serial;
        cx.defer_in(w, move |s, _, cx| {
            if serial != s.reading.serial || preview != s.secondary_reader() {
                return;
            }
            let to = (if preview { &s.preview } else { &s.reader })
                .read(cx)
                .cursor();
            if from == to {
                s.reading.last_cursor_key = last;
                return;
            }
            let now = cx.background_executor().now();
            if last.is_some_and(|(at, time)| {
                at == from && now.saturating_duration_since(time) < Duration::from_millis(600)
            }) {
                let moved = if preview {
                    s.extend_preview_move(to, cx)
                } else {
                    s.session.extend_cursor_move(to)
                };
                if !moved {
                    return;
                }
            } else {
                s.record_reader_move(preview, from, cx);
            }
            s.reading.last_cursor_key = Some((to, now));
        });
    }
    pub(super) fn remember_position(&mut self, cx: &App) {
        if self.page == Page::Code && self.content_loaded && !self.editing_conflict {
            use gpui_component::input::RopeExt;
            let input = self.reader.read(cx);
            let mut offset = input.cursor();
            // Scrolling alone leaves the caret behind. Preserve the first
            // fully visible line so a clipped anchor does not trigger a new jump.
            let height = f32::from(self.reading.bounds[0].get().size.height);
            let row = input.cursor_position().line as usize;
            let y = self.viewport.row_y(false, row);
            if !self.tools.modified
                && self.rendered.is_none()
                && self.picture.is_none()
                && height > 0.
                && self.viewport.row_height() > 0.
                && (y < viewport::READER_INSET
                    || y + self.viewport.row_height() > height - viewport::READER_INSET)
            {
                let first = self
                    .viewport
                    .first_visible()
                    .min(input.text().lines_len().saturating_sub(1));
                offset = input.text().line_start_offset(first);
            }
            if let Some(p) = &self.selected {
                if self.rendered.is_none()
                    && self.picture.is_none()
                    && height > 0.
                    && self.reading.tabs.paths().contains(p)
                {
                    self.reading.tabs.scroll.insert(
                        p.clone(),
                        (self.viewport.x[0].get(), input.scroll_top().into()),
                    );
                }
                self.reading.tabs.remember(p, offset, &self.content);
            }
            // History follows the caret, even when the tab will reopen at a
            // different reading position after a scroll.
            self.session.remember(input.cursor());
        }
    }
    pub(super) fn navigate_at(
        &mut self,
        at: navigation::Position,
        intent: Intent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Code
            || !self.content_loaded
            || self.tools.modified
            || self.editing_conflict
        {
            return;
        }
        let Some(offset) = at.offset(&self.content) else {
            return;
        };
        // A secondary click does not move the caret. Move it only when the
        // user chooses navigation so Back returns to the clicked symbol.
        self.reader.update(cx, |r, cx| {
            r.set_cursor_position(cursor(&self.content, offset), w, cx);
            r.focus(w, cx);
        });
        self.navigate_symbol(intent, cx);
    }

    pub(super) fn navigate_symbol(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if self.tools.modified {
            self.status = tr("请先保存修改，再查询符号").into();
            cx.notify();
            return;
        }
        if !matches!(self.overlay, Overlay::Search | Overlay::None) || self.dialog != Dialog::None {
            return;
        }
        let preview = self.secondary_reader();
        if preview && self.lookup.pending_preview.is_some() {
            return;
        }
        let source = if preview {
            self.reading.preview.as_ref().map(|t| t.source.clone())
        } else if self.page == Page::Code && self.content_loaded && !self.editing_conflict {
            self.selected
                .as_ref()
                .and_then(|p| self.reading.sources.get(p))
                .cloned()
        } else {
            None
        };
        let Some(source) = source else {
            self.status = tr("请在源码或搜索预览中定位符号").into();
            cx.notify();
            return;
        };
        let reader = if preview { &self.preview } else { &self.reader }.read(cx);
        let offset = reader.cursor();
        let text: Arc<str> = Arc::from(reader.value().as_ref());
        self.resolve_symbol(source, text, offset, intent, None, cx);
    }

    pub(super) fn click_intent(&self, modifiers: Modifiers, force: bool) -> Option<Intent> {
        let gesture = pointer_gesture(modifiers, force)?;
        match self.shortcut_runtime.resolve(&gesture)?.id {
            "implementation" => Some(Intent::Implementations),
            "declaration" => Some(Intent::Smart),
            "references" => Some(Intent::References),
            _ => None,
        }
    }

    pub(super) fn resolve_symbol(
        &mut self,
        source: SourceId,
        text: Arc<str>,
        offset: usize,
        intent: Intent,
        review: Option<review_code::Snapshot>,
        cx: &mut Context<Self>,
    ) {
        let preview = self.secondary_reader();
        self.reading.invalidate();
        self.reading.review = review;
        let seq = self.reading.serial;
        self.reading.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.reading.cancel.clone();
        let key = self.session.key();
        let db = self.index_path.clone().filter(|_| self.index_ready);
        let files = self.files.clone();
        let tx = self.sender.clone();
        let go = self.go_overrides();
        let roots = self.settings.sdk_roots.clone();
        // Do not send a historical snapshot or a merge draft as the open
        // working-tree document to the language server.
        let server = if self.reading.review.is_some() || self.lookup.review.is_some() {
            None
        } else {
            self.server.clone()
        };
        let scan_mib = self.settings.scan_file_mib;
        let analysis = self.analysis.clone();
        let wake = self.diff_ready.clone();
        let refresh = self.reading.jumps.request();
        self.reading.route = None;
        let name = text
            .split_at_checked(offset)
            .and_then(|(before, after)| {
                words::hover_span(source.path(), offset, before.chars().rev(), after.chars())
            })
            .map_or(tr("符号"), |range| &text[range]);
        let title = candidates::title(name, intent);
        let label = match intent {
            Intent::Smart => tr("正在分析符号…"),
            Intent::Declaration => tr("正在查找定义…"),
            Intent::Implementations => tr("正在查找实现…"),
            Intent::Interfaces => tr("正在查找接口…"),
            Intent::References => tr("正在查找引用…"),
        };
        self.begin_navigation(title, label.into(), offset, None, cx);
        std::thread::spawn(move || {
            // Only the first checked answer can change the current view.
            // A late LSP reply can still update the next jump.
            let sent = AtomicBool::new(false);
            let publish = |result, cached| {
                if !cancel.load(Ordering::Relaxed) && !sent.swap(true, Ordering::Relaxed) {
                    let _ = tx.send(Response::Navigation {
                        key: key.clone(),
                        seq,
                        preview,
                        offset,
                        cached,
                        result,
                    });
                    let _ = wake.try_send(());
                }
            };
            let lookup = refresh.lookup(server.as_deref(), &source, &text, offset, intent);
            let cached = lookup.as_ref().and_then(|q| q.read());
            let hit = cached.is_some();
            let race = !hit
                && intent != Intent::References
                && server.as_ref().is_some_and(|c| c.resuming_go(&source));
            if let Some(result) = cached {
                publish(Ok(result), Some((intent, refresh.cancel.clone())));
            }
            let resolve = |local: bool| {
                let index = db
                    .as_ref()
                    .and_then(|p| navigation::open_index(p, source.project_root()).ok());
                let result = navigation::resolve_with_analysis(
                    index.as_ref(),
                    navigation::Query {
                        source: &source,
                        text: &text,
                        offset,
                        intent,
                        // A local or cached single hit opens a new document,
                        // cancelling its reader before the server is ready.
                        cancel: if !local && (hit || race) {
                            &refresh.cancel
                        } else {
                            &cancel
                        },
                    },
                    &files,
                    go.clone(),
                    &roots,
                    if local { None } else { server.as_deref() },
                    navigation::Scan {
                        mib: scan_mib,
                        cache: &analysis,
                    },
                );
                if !local && let (Some(q), Ok(r)) = (&lookup, &result) {
                    q.update(r);
                }
                if !hit && (!local || result.as_ref().is_ok_and(|r| r.verified_jump())) {
                    publish(result, None);
                }
            };
            std::thread::scope(|scope| {
                if race {
                    scope.spawn(|| resolve(true));
                }
                resolve(false);
            });
        });
        cx.notify();
    }
    pub(super) fn navigation_result(
        &mut self,
        result: anyhow::Result<Resolution>,
        cached: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use navigation_feedback::Route;
        let showing = self.reading.loading_candidates();
        self.reading.progress = None;
        self.reading.route = if cached {
            Some(Route::Cached)
        } else {
            result
                .as_ref()
                .ok()
                .map(|r| r.server.clone().map_or(Route::Builtin, Route::Server))
        };
        match result {
            Err(e) => {
                if let Some(dep) = e.downcast_ref::<navigation::MissingGoModule>() {
                    self.reading.route = Some(Route::MissingModule(e.to_string()));
                    let name = dep.module.rsplit('/').next().unwrap_or(&dep.module);
                    self.show_navigation_notice(
                        tf!(
                            "请先下载 {name}@{}",
                            "Download {name}@{} first",
                            dep.version
                        ),
                        window,
                        cx,
                    );
                } else {
                    self.show_navigation_notice(e.to_string(), window, cx);
                }
            }
            Ok(r) if r.candidate_count() == 0 => {
                if let Some(report) = &r.server
                    && report.phase == navigation::lsp::Phase::MissingPackage
                {
                    self.show_navigation_notice(report.detail.clone(), window, cx);
                    return;
                }
                if let Some(navigation::lsp::Phase::FileLimit(mib)) =
                    r.server.as_ref().map(|r| r.phase)
                {
                    self.show_navigation_notice(
                        tf!("超过 LSP 单文件上限 {mib} MiB，请在「语言与工具链 → 高级设置」中调整", "File exceeds the {mib} MiB LSP limit. Adjust it in Languages & Tools → Advanced"
                        ),
                        window,
                        cx,
                    );
                    return;
                }
                let message = if self.indexing {
                    tr("索引准备中，请稍后重试")
                } else if r.truncated {
                    tr("仅查找了部分源码，暂未定位到")
                } else {
                    match r.intent {
                        Intent::References => tr("未找到引用"),
                        Intent::Implementations => tr("未找到实现"),
                        Intent::Interfaces => tr("未找到接口"),
                        _ => tr("未找到定义"),
                    }
                };
                self.show_navigation_notice(format!("{message} · {}", r.name), window, cx);
            }
            Ok(mut r)
                if r.deferred.is_empty()
                    && r.targets.len() == 1
                    && (!r.truncated
                        || self.reading.review.is_some()
                        || self.lookup.review.is_some()) =>
            {
                self.open_target(r.targets.remove(0), cx)
            }
            Ok(r) => {
                self.status = tf!(
                    "{} · {} 个候选",
                    "{} · Candidates: {}",
                    r.name,
                    r.candidate_count()
                );
                if !showing {
                    self.present_candidates(window, cx);
                }
                self.candidate_query
                    .update(cx, |q, cx| q.set_value("", window, cx));
                self.reading.candidate_colors.clear();
                let tx = self.sender.clone();
                let seq = self.reading.serial;
                let key = self.session.key();
                let cancel = self.reading.cancel.clone();
                let snippets = r
                    .targets
                    .iter()
                    .take(128)
                    .map(|t| (t.source.path().to_owned(), t.line.clone()))
                    .collect::<Vec<_>>();
                // Deliver the selectable list immediately, then decorate it in
                // the background. Never parse candidate text during a frame.
                if !snippets.is_empty() {
                    std::thread::spawn(move || {
                        let mut colors = Vec::with_capacity(snippets.len());
                        for (path, line) in snippets {
                            if cancel.load(Ordering::Relaxed) {
                                return;
                            }
                            colors.push(alula_code::highlight(&path, &line).unwrap_or_default());
                        }
                        let _ = tx.send(Response::SnippetColors(key, seq, colors));
                    });
                }
                self.reading.candidates = Some(r);
                self.reading.filter_candidates("");
            }
        }
    }
    fn open_target(&mut self, t: Target, cx: &mut Context<Self>) {
        self.reading.candidates = None;
        if let Some(snapshot) = self.reading.review.take() {
            self.open_review_target(snapshot, t, cx);
        } else if self.secondary_reader() {
            self.follow_preview(t, cx);
        } else {
            self.goto_source(t, cx);
        }
    }
    fn showing_source(&self, t: &Target) -> bool {
        self.page == Page::Code
            && self.content_loaded
            && self.picture.is_none()
            && !self.editing_conflict
            && !self.tools.modified
            && !self.tools.saving
            && self
                .selected
                .as_ref()
                .and_then(|p| self.reading.sources.get(p))
                == Some(&t.source)
    }

    pub(super) fn can_reuse_source(&self, t: &Target) -> bool {
        self.showing_source(t) && t.verify(&self.content)
    }

    pub(super) fn jump_in_source(
        &mut self,
        t: &Target,
        keep_preview: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(offset) = t.position.offset(&self.content) else {
            return;
        };
        let Some(path) = self.selected.clone() else {
            return;
        };
        self.remember_position(cx);
        self.reading.tabs.open(&path, TabOpen::Keep);
        if !keep_preview {
            self.rendered = None;
        }
        self.session
            .jump_with_view(path, Some(offset), self.rendered.is_some());
        self.reveal_source_position(offset, w, cx);
    }

    pub(super) fn reveal_source_position(
        &mut self,
        offset: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status = if self.selected.as_ref().is_some_and(|p| p.is_absolute()) {
            tr("只读依赖").into()
        } else {
            String::new()
        };
        self.reveal_reader_position(cursor(&self.content, offset), w, cx);
    }

    pub(super) fn reveal_reader_position(
        &mut self,
        pos: Position,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reading.invalidate();
        self.tools.menu = None;
        self.reader.update(cx, |r, cx| {
            if self.rendered.is_some() {
                // Align the heading using the actual heights of projections,
                // wrapped paragraphs and gaps. Repeated jumps also scroll.
                r.restore_viewport_row(pos.line as usize, px(0.));
            } else {
                self.viewport.reveal(false, r, Some(r.scroll_top()));
            }
            r.set_cursor_position(pos, w, cx)
        });
        self.drawers.follow(pos.line as usize);
        cx.notify();
    }

    pub(super) fn goto_source(&mut self, t: Target, cx: &mut Context<Self>) {
        if !self.showing_source(&t)
            || (t.evidence == navigation::Evidence::File && media::markdown(t.source.path()))
        {
            self.load_target(t, cx);
            return;
        }
        // The candidate may have been open while another process edited the
        // file. Check the on-disk revision without unloading the visible reader.
        self.dismiss_search(cx);
        self.reading.invalidate();
        let key = self.session.key();
        let seq = self.reading.serial;
        let at = self.reader.read(cx).cursor();
        let tx = self.sender.clone();
        let reader_bytes = self.reader_file_limit();
        let wake = self.diff_ready.clone();
        std::thread::spawn(move || {
            let result = t.source.read(reader_bytes).and_then(|text| {
                anyhow::ensure!(t.verify(&text), tr("源码已修改，请重新查询"));
                Ok(t)
            });
            let _ = tx.send(Response::VerifiedTarget(key, seq, Some(at), result));
            let _ = wake.try_send(());
        });
        cx.notify();
    }

    // The same URI after a server restart can carry a different version.
    // Only retain snapshots still reachable from an open tab or navigation.
    pub(super) fn prune_virtual_sources(&mut self) {
        let tabs = self.reading.tabs.paths();
        self.reading.sources.retain(|p, id| {
            !matches!(id.origin(), navigation::Origin::Virtual(_))
                || self.session.retains(p)
                || tabs.contains(p)
        });
    }
    pub(super) fn load_target(&mut self, mut t: Target, cx: &mut Context<Self>) {
        if self.root.as_deref() != Some(t.source.project_root()) {
            return;
        }
        if self.tools.saving || self.editing_conflict {
            self.warn_switch(tr("切换文件"), cx);
            return;
        }
        self.dismiss_search(cx);
        self.overlay = Overlay::None;
        if matches!(t.source.origin(), navigation::Origin::Virtual(_)) {
            self.prune_virtual_sources();
            if let Some(existing) = self
                .reading
                .sources
                .values()
                .find(|id| id.same_virtual_snapshot(&t.source))
            {
                t.source = existing.clone();
            }
        }
        let path = t
            .source
            .git_path()
            .map(Path::to_owned)
            .unwrap_or_else(|| t.source.root().join(t.source.path()));
        self.reading.sources.insert(path.clone(), t.source.clone());
        self.reading.pending = Some(t);
        self.open_worktree_line(path, None, cx);
    }
    pub(super) fn activate_candidate(
        &mut self,
        row: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(&i) = self.reading.candidate_rows.get(row) else {
            return;
        };
        let Some(r) = self.reading.candidates.as_ref() else {
            return;
        };
        self.leave_candidate_filter(w, cx);
        if let Some(t) = r.targets.get(i).cloned() {
            self.open_target(t, cx);
        } else if let Some(item) = r.deferred.get(i - r.targets.len()).cloned() {
            self.load_java_candidate(item, cx);
        }
    }

    fn load_java_candidate(
        &mut self,
        item: navigation::lsp::JavaCandidate,
        cx: &mut Context<Self>,
    ) {
        let preview = self.secondary_reader();
        let offset = (if preview { &self.preview } else { &self.reader })
            .read(cx)
            .cursor();
        let Some(results) = self.reading.candidates.as_ref() else {
            return;
        };
        let title = candidates::title(&results.name, results.intent);
        let rows = results.candidate_count();
        self.reading.invalidate();
        self.reading.cancel = Arc::new(AtomicBool::new(false));
        self.begin_navigation(
            title,
            tf!("正在读取 {} 的源码…", "Loading source for {}…", item.name()),
            offset,
            Some(rows),
            cx,
        );
        let cancel = self.reading.cancel.clone();
        let server = self.server.clone();
        let key = self.session.key();
        let seq = self.reading.serial;
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        std::thread::spawn(move || {
            let result = server
                .ok_or_else(|| anyhow::anyhow!(tr("语言服务已关闭")))
                .and_then(|s| s.resolve_java_candidate(&item, &cancel));
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(Response::Navigation {
                    key,
                    seq,
                    preview,
                    offset,
                    cached: None,
                    result,
                });
                let _ = wake.try_send(());
            }
        });
        cx.notify();
    }
    pub(super) fn reader_view(&self, preview: bool, cx: &mut Context<Self>) -> AnyElement {
        let path = if preview {
            self.reading.preview.as_ref().map(|t| t.source.path())
        } else {
            self.selected.as_deref()
        };
        let numbered = self.show_numbers(path);
        let body = self.reader_body(preview, numbered, cx);
        self.gutter(body, preview, numbered, cx)
    }

    // Only the text viewport is translated. All line-based controls are
    // siblings of its clipping rectangle, including in read-only previews.
    fn reader_body(&self, preview: bool, numbered: bool, cx: &mut Context<Self>) -> AnyElement {
        let reader = if preview { &self.preview } else { &self.reader };
        let bounds = self.reading.bounds[usize::from(preview)].clone();
        let source = !preview && self.page == Page::Code;
        let ix = usize::from(preview);
        let wrapped = self.reader_wrapped(preview);
        let pan = if wrapped {
            0.
        } else {
            self.viewport.x[ix].get()
        };
        let width = self.viewport.width(ix, self.settings.font_size);
        let body = div()
            .size_full()
            .overflow_hidden()
            .bg(cx
                .theme()
                .highlight_theme
                .style
                .editor_background
                .unwrap_or(cx.theme().background))
            .text_color(
                cx.theme()
                    .highlight_theme
                    .style
                    .editor_foreground
                    .unwrap_or(cx.theme().foreground),
            )
            .relative()
            .child(
                canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .when(numbered, |d| {
                let reader = reader.clone();
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |rect, _, w, cx| {
                            let input = reader.read(cx);
                            let caret = input.cursor_position().line as usize;
                            let starts = input.code_row_starts();
                            let start = starts.get(caret).copied().unwrap_or(caret);
                            let end = starts.get(caret + 1).copied().unwrap_or(start + 1);
                            let (scroll, height, _) = input.code_viewport();
                            let top =
                                rect.top() + px(viewport::READER_INSET) + height * start as f32
                                    - scroll;
                            if let Some(color) = cx.theme().highlight_theme.style.editor_active_line
                            {
                                w.paint_quad(fill(
                                    Bounds::new(
                                        point(rect.left(), top),
                                        size(rect.size.width, height * (end - start) as f32),
                                    ),
                                    color,
                                ));
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            // Capture before Input moves the caret. Commit on release only,
            // after distinguishing a click from a drag or force-click.
            .capture_any_mouse_down(cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                if e.button != MouseButton::Left {
                    return;
                }
                s.cancel_navigation(cx);
                s.reading.last_cursor_key = None;
                let plain = e.modifiers == Modifiers::default();
                if source && plain {
                    s.resume_reader_preload(cx);
                }
                if s.reading.notice.take().is_some() {
                    cx.notify()
                }
                let click = s.click_intent(e.modifiers, false);
                let force = s.click_intent(e.modifiers, true);
                if force.is_some() {
                    arm_pressure();
                }
                let origin = (plain && e.click_count == 1 && (preview || source)).then(|| {
                    (if preview { &s.preview } else { &s.reader })
                        .read(cx)
                        .cursor()
                });
                s.reading.pressed = Some(Press {
                    start: e.position,
                    click,
                    force,
                    origin,
                });
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if e.click_count == 3 && e.modifiers == Modifiers::default() {
                        s.reading.pressed = None;
                        let input = if preview { &s.preview } else { &s.reader };
                        select_line(input, w, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    let Some(Press {
                        start,
                        click,
                        force,
                        origin,
                    }) = s.reading.pressed.take()
                    else {
                        return;
                    };
                    let intent = if force.is_some() && take_pressure() {
                        force
                    } else {
                        click
                    };
                    if preview != s.secondary_reader()
                        || (start.x - e.position.x).abs() > px(5.)
                        || (start.y - e.position.y).abs() > px(5.)
                    {
                        return;
                    }
                    if let Some(intent) = intent {
                        if !preview && let Some(left) = s.preview_left {
                            let offset = s.reader.read(cx).index_for_mouse_position(start);
                            s.review_symbol(
                                review_code::Pane::Diff(left),
                                offset,
                                intent,
                                start,
                                cx,
                            );
                        } else {
                            s.navigate_symbol(intent, cx);
                            s.reading.mouse_anchor = Some(start);
                        }
                    } else if let Some(from) = origin {
                        let input = (if preview { &s.preview } else { &s.reader }).read(cx);
                        if input.cursor() == from || !input.code_selection().is_empty() {
                            return;
                        }
                        s.record_reader_move(preview, from, cx);
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(-pan))
                    // An inline commit can pan past the widest source line.
                    // Keep the input and its scrollbar against the viewport's right edge.
                    .right_0()
                    .top_0()
                    .h_full()
                    .when(!wrapped, |d| d.min_w(px(width)))
                    .child(
                        Input::new(reader)
                            .code_wrap(wrapped)
                            .px_0()
                            .py(px(viewport::READER_INSET))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(self.settings.font_size))
                            .h_full()
                            .appearance(false)
                            .disabled(!source || !self.tools.editing || self.busy),
                    ),
            )
            .child(self.reader_layer(preview, cx))
            .when(source, |d| d.children(self.source_change_marks(cx)))
            .when(!preview, |d| d.children(self.find_marks(px(0.))));
        if !source {
            return body.into_any_element();
        }
        let tip = self.viewport.note.get().and_then(|area| {
            let record = self.shown_attribution(cx)?;
            let at = area.origin - self.reading.bounds[0].get().origin;
            Some(
                div()
                    .id(("inline-author", record.line))
                    .debug_selector(|| "inline-author".into())
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .w(area.size.width)
                    .h(area.size.height)
                    .tooltip(move |w, cx| {
                        gutter::commit_tip(Some(&record), "inline-commit-tip".into(), w, cx)
                    }),
            )
        });
        body.children(tip)
            .child(div().absolute().inset_0().on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, w, cx| {
                    let offset = s
                        .reader
                        .read(cx)
                        .index_for_mouse_position(w.mouse_position());
                    s.show_line_menu(source_tools::MenuTarget::Text(offset), w, cx)
                }),
            ))
            .into_any_element()
    }
}

impl Workspace {
    /// The minimap mirrors the caret. GPUI keeps the editor's actual scroll
    /// offset private, so the strip deliberately does not fake a visible band.
    pub(super) fn source_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let input = self.reader_view(false, cx);
        let Some(overview) = self
            .reading
            .overview
            .clone()
            .filter(|_| self.page == Page::Code && !self.settings.hide_minimap)
        else {
            return input;
        };
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measured = bounds.clone();
        let scanlines = overview.scanlines().len();
        let map = overview.clone();
        let reader = self.reader.clone();
        let context_map = overview.clone();
        let menu_bounds = bounds.clone();
        let strip = canvas(
            move |b, _, _| measured.set(b),
            move |b, _, w, cx| {
                let height = f32::from(b.size.height);
                let step = height / map.scanlines().len().max(1) as f32;
                let row = reader.read(cx).cursor_position().line;
                let y = map.bucket(row) as f32 * step;
                w.paint_quad(fill(
                    Bounds::new(b.origin + point(px(0.), px(y)), size(b.size.width, px(3.))),
                    cx.theme().accent,
                ));
                for (i, (indent, len)) in map.scanlines().enumerate() {
                    if len == 0 {
                        continue;
                    }
                    let pos = b.origin + point(px(4. + f32::from(indent)), px(i as f32 * step));
                    w.paint_quad(fill(
                        Bounds::new(pos, size(px(f32::from(len)), px(1.))),
                        cx.theme().muted_foreground.opacity(0.55),
                    ));
                }
            },
        )
        .size_full();
        div()
            .flex()
            .size_full()
            .child(div().flex_1().min_w_0().h_full().child(input))
            .child(
                div()
                    .w(px(alula_view::WIDTH as f32))
                    .h_full()
                    .cursor_pointer()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .w_full()
                            .debug_selector(|| "source-minimap".into())
                            .h(px((scanlines * 3) as f32))
                            .max_h_full()
                            .child(strip)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                    let rect = bounds.get();
                                    let fraction = f32::from(e.position.y - rect.origin.y)
                                        / f32::from(rect.size.height).max(1.);
                                    if let Some(row) = overview.hit(
                                        (fraction * overview.scanlines().len() as f32) as usize,
                                    ) {
                                        let from = s.reader.read(cx).cursor();
                                        s.reader.update(cx, |i, cx| {
                                            s.viewport.reveal(false, i, Some(i.scroll_top()));
                                            i.set_cursor_position(Position::new(row, 0), w, cx)
                                        });
                                        s.record_reader_move(false, from, cx);
                                        cx.notify()
                                    }
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                    let rect = menu_bounds.get();
                                    let y = f32::from(e.position.y - rect.origin.y)
                                        / f32::from(rect.size.height).max(1.);
                                    if let Some(row) = context_map
                                        .hit((y * context_map.scanlines().len() as f32) as usize)
                                    {
                                        s.show_source_menu(
                                            navigation::Position {
                                                row: row as usize,
                                                byte: 0,
                                            },
                                            w,
                                            cx,
                                        );
                                    }
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }
}
