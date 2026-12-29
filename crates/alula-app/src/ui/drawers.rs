//! Bottom sections share a gesture and animation, never their scroll positions.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
mod sticky;
use std::{cell::Cell, rc::Rc};

const BAR: f32 = 36.;
// Reserve four complete rows below the history filters, unless the sidebar
// itself is too short. The file list still gets priority in a short window.
const MIN_HISTORY: f32 = 4. * 48. + 40.;

#[derive(Clone, Copy)]
struct Drag {
    outline: bool,
    stash: bool,
    origin: f32,
    height: f32,
    opened: bool,
    moved: bool,
}
impl Drag {
    fn section(self) -> usize {
        if self.stash {
            2
        } else {
            usize::from(self.outline)
        }
    }

    fn target(&mut self, y: f32) -> Option<f32> {
        let distance = self.origin - y;
        self.moved |= distance.abs() >= 5.;
        self.moved.then_some(self.height + distance)
    }
}

use alula_view::Transition;

#[derive(Clone, Copy)]
enum PendingSymbol {
    Row(usize),
    FirstMatch,
}

pub(super) struct Drawers {
    pub resume: Option<comparison::ReviewPosition>,
    // The Git segment resumes a review. Esc and explicit Changes commands
    // still navigate to their own destinations.
    pub git_return: Option<Page>,
    pub stash_scroll: UniformListScrollHandle,
    pub stash_files_scroll: UniformListScrollHandle,
    pub history_scroll: UniformListScrollHandle,
    pub outline_scroll: UniformListScrollHandle,
    pub outline_filter: SharedString,
    pub outline: Vec<navigation::OutlineItem>,
    // Lexical parent of each declaration, including nested functions. Drawer
    // ownership is deliberately separate (e.g. fields belong to types).
    scope_parent: Vec<Option<usize>>,
    preview_row: Option<usize>,
    visible: Vec<usize>,
    folded: BTreeSet<usize>,
    outline_message: String,
    outline_due: Option<Instant>,
    outline_updating: bool,
    outline_truncated: bool,
    reset_outline_filter: bool,
    pending_symbol: Option<PendingSymbol>,
    matched_symbols: Option<usize>,
    pub outline_token: Arc<AtomicBool>,
    pub go_token: Arc<AtomicBool>,
    pub go_markers: std::collections::BTreeMap<usize, navigation::GoMarker>,
    pub changes_path: Option<PathBuf>,
    pub stash_path: Option<PathBuf>,
    pub saved_commit: Option<String>,
    pub history_error: bool,
    motion: [Transition; 3],
    targets: [bool; 3],
    fractions: [f32; 3],
    last: Instant,
    drag: Option<Drag>,
    rendered: Rc<Cell<f32>>,
    stash_rendered: Rc<Cell<f32>>,
    pub browsing: bool,
    pub pane_height: f32,
    pub from_list: bool,
}
impl Default for Drawers {
    fn default() -> Self {
        Self {
            resume: None,
            git_return: None,
            stash_scroll: Default::default(),
            stash_files_scroll: Default::default(),
            history_scroll: Default::default(),
            outline_scroll: Default::default(),
            outline_filter: Default::default(),
            outline: vec![],
            scope_parent: vec![],
            preview_row: None,
            visible: vec![],
            folded: BTreeSet::new(),
            outline_message: String::new(),
            outline_due: None,
            outline_updating: false,
            outline_truncated: false,
            reset_outline_filter: true,
            pending_symbol: None,
            matched_symbols: None,
            outline_token: Default::default(),
            go_token: Default::default(),
            go_markers: Default::default(),
            changes_path: None,
            stash_path: None,
            saved_commit: None,
            history_error: false,
            motion: std::array::from_fn(|_| Transition::new(false, 185.)),
            targets: [false; 3],
            fractions: [0.; 3],
            last: Instant::now(),
            drag: None,
            rendered: Default::default(),
            stash_rendered: Default::default(),
            browsing: false,
            pane_height: 0.,
            from_list: false,
        }
    }
}
impl Drawers {
    fn height_limit(&self, outline: bool) -> f32 {
        if self.pane_height <= 0. {
            return 3000.;
        }
        (self.pane_height * if outline { 0.68 } else { 0.82 })
            .min(self.pane_height - 149.)
            .max(BAR)
    }

    fn compact_history(&self, height: f32) -> bool {
        self.pane_height > 0. && self.pane_height - BAR - height < 300.
    }

    pub fn frame(
        &mut self,
        history: bool,
        settings: &Settings,
        reduced: bool,
        w: &Window,
        cx: &App,
    ) {
        let now = cx.background_executor().now();
        let dt = now.saturating_duration_since(self.last).as_secs_f64() * 1000.;
        self.last = now;
        let targets = [history, settings.outline_open, settings.stash_open];
        let dragging = self.drag.filter(|d| d.moved).map(|d| d.section());
        for (i, open) in targets.into_iter().enumerate() {
            // Start (or reverse) at the last painted position. Time spent idle
            // before clicking the header does not belong to the animation.
            let elapsed = if self.targets[i] == open {
                dt.min(35.)
            } else {
                0.
            };
            let m = &mut self.motion[i];
            self.fractions[i] = m.advance(open, elapsed, reduced || dragging == Some(i));
            if m.running() {
                w.request_animation_frame()
            }
        }
        self.targets = targets;
    }
    pub fn filter_outline(&mut self, query: &str) {
        self.pending_symbol = None;
        let needle = query.trim().to_lowercase();
        let mut visible = vec![false; self.outline.len()];
        self.matched_symbols = None;
        if needle.is_empty() {
            for (i, item) in self.outline.iter().enumerate() {
                visible[i] = item
                    .parent
                    .is_none_or(|p| visible[p] && !self.folded.contains(&p));
            }
        } else {
            // Keep context without counting non-matching ancestors as hits.
            let mut hits = 0;
            for (i, item) in self.outline.iter().enumerate().rev() {
                if item.label.to_lowercase().contains(&needle) {
                    visible[i] = true;
                    hits += 1;
                }
                if visible[i]
                    && let Some(parent) = item.parent
                {
                    visible[parent] = true;
                }
            }
            self.matched_symbols = Some(hits);
        }
        self.visible = (0..visible.len()).filter(|&i| visible[i]).collect();
    }

    fn first_matching_symbol(&self, query: &str) -> Option<usize> {
        let query = query.trim().to_lowercase();
        self.visible
            .iter()
            .copied()
            .find(|&i| self.outline[i].label.to_lowercase().contains(&query))
    }

    fn current(&self, row: usize) -> Option<usize> {
        let mut i = self
            .outline
            .partition_point(|t| t.target.position.row <= row)
            .checked_sub(1)?;
        while self.visible.binary_search(&i).is_err() {
            i = self.outline[i].parent?;
        }
        Some(i)
    }
    pub fn cursor_moved(&mut self, row: usize) {
        self.pending_symbol = None;
        if !self.outline_updating {
            self.follow(row);
        }
    }

    pub fn follow(&self, row: usize) {
        if let Some(active) = self.current(row)
            && let Ok(index) = self.visible.binary_search(&active)
        {
            self.outline_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
    }

    pub fn go_jump(&self, row: usize) -> Option<(navigation::Position, &'static str)> {
        let item = self.go_markers.get(&row)?;
        Some((item.position, if item.interface { "↓" } else { "↑" }))
    }

    // An unfinished parse may still describe a preceding edit. Only park
    // an outline known to match the document, never a pending navigation.
    pub fn park(&mut self, keep_source: bool) -> Self {
        if !keep_source || self.outline_updating {
            self.clear_outline();
        } else {
            self.pending_symbol = None;
            self.go_token.store(true, Ordering::Relaxed);
            self.outline_token.store(true, Ordering::Relaxed);
        }
        std::mem::take(self)
    }

    fn cancel_outline_work(&mut self) {
        self.go_token.store(true, Ordering::Relaxed);
        self.go_markers.clear();
        self.outline_token.store(true, Ordering::Relaxed);
        self.pending_symbol = None;
        self.outline_due = None;
        self.outline_updating = false;
    }

    // Never carry numeric indices over an edit. A declaration with the same
    // label and enclosing type is reusable only when it is unambiguous.
    fn replace_outline(&mut self, snapshot: navigation::OutlineSnapshot) -> Option<usize> {
        fn key(
            items: &[navigation::OutlineItem],
            i: usize,
        ) -> (navigation::OutlineKind, &str, Option<&str>) {
            let item = &items[i];
            (
                item.kind,
                &item.label,
                item.parent.map(|p| items[p].label.as_str()),
            )
        }
        self.outline_truncated = snapshot.truncated;
        let old = std::mem::replace(&mut self.outline, snapshot.items);
        self.scope_parent.clear();
        let mut parent: Option<usize> = None;
        for (i, item) in self.outline.iter().enumerate() {
            while let Some(p) = parent
                && self.outline[p].end_row < item.target.position.row
            {
                parent = self.scope_parent[p];
            }
            self.scope_parent.push(parent);
            if sticky::is_scope(item) {
                parent = Some(i);
            }
        }
        let pending = match self.pending_symbol {
            Some(PendingSymbol::Row(i)) => Some(i),
            _ => None,
        };
        if self.folded.is_empty() && pending.is_none() {
            return None;
        }
        let mut positions = std::collections::HashMap::new();
        for i in 0..self.outline.len() {
            positions
                .entry(key(&self.outline, i))
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
        }
        let lookup = |i| positions.get(&key(&old, i)).copied().flatten();
        self.folded = self.folded.iter().copied().filter_map(lookup).collect();
        pending
            .filter(|&i| !(0..old.len()).any(|j| i != j && key(&old, i) == key(&old, j)))
            .and_then(lookup)
    }

    pub fn clear_outline(&mut self) {
        self.cancel_outline_work();
        self.outline_truncated = false;
        self.reset_outline_filter = true;
        self.matched_symbols = None;
        self.outline.clear();
        self.scope_parent.clear();
        self.preview_row = None;
        self.visible.clear();
        self.folded.clear();
        self.outline_message.clear();
        self.outline_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}
impl Workspace {
    pub(super) fn remember_git_tab(&mut self) {
        match self.page {
            Page::History | Page::Compare | Page::Stashes => {
                self.drawers.git_return = Some(self.page)
            }
            Page::Changes if !self.editing_conflict => {
                self.drawers.changes_path = self.selected.clone();
                self.drawers.git_return = self.drawers.browsing.then_some(Page::Changes);
            }
            _ => {}
        }
    }

    pub(super) fn open_git_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Code || self.parked_merge.is_some() {
            self.nav(Page::Changes, cx);
            return;
        }
        let page = match self.drawers.git_return {
            Some(Page::History) => Page::History,
            Some(Page::Stashes) if self.settings.stash_open => Page::Stashes,
            Some(Page::Compare) if self.has_compare_base(&self.comparison.base) => Page::Compare,
            _ => Page::Changes,
        };
        let drawer_open = self.drawers.git_return == Some(Page::Changes);
        let origin = self.return_page;
        self.nav_with_review(page, Some(w), cx);
        if self.page == page {
            if matches!(page, Page::History | Page::Compare | Page::Stashes) {
                self.return_page = origin;
            } else if drawer_open {
                self.open_drawer(false, true, cx);
            }
        }
    }

    pub(super) fn remember_history(&mut self) {
        // A rapid Git → Files → Git cycle may interrupt the listing or file
        // request. Keep the pending position until a real selection replaces it.
        if !self.content_loaded
            && self.drawers.resume.as_ref().is_some_and(|pos| {
                matches!(&pos.target, DiffTarget::Commit(id) if self.selected_commit.as_ref() == Some(id))
                    && self.selected.as_ref().is_none_or(|path| path == &pos.path)
            })
        {
            return;
        }
        self.drawers.resume = None;
        if self.content_loaded
            && let (Some(commit), Some(path)) = (&self.selected_commit, &self.selected)
            && matches!(&self.display.target, Some(DiffTarget::Commit(id)) if id == commit)
        {
            self.drawers.resume =
                Some(self.take_review_position(DiffTarget::Commit(commit.clone()), path.clone()));
        }
    }

    pub(super) fn show_history(
        &mut self,
        branch: String,
        revision: Option<String>,
        query: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline.branch = Some(branch);
        self.timeline.next_revision = revision;
        self.timeline.query = query.clone();
        self.history_anchor = None;
        self.drawers.resume = None;
        self.log_query.update(cx, |i, cx| i.set_value(query, w, cx));
        self.review_filter
            .update(cx, |i, cx| i.set_value("", w, cx));
        if self.page == Page::History {
            self.load_history(false, cx)
        } else {
            self.nav(Page::History, cx)
        }
    }

    pub(super) fn enter_history(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.drawers.from_list) {
            self.load_changed_files(cx);
            return;
        }
        if self.history_anchor.is_none()
            && self.timeline.next_revision.is_none()
            && self.timeline.scope.is_some()
            && !self.drawers.history_error
            && let Some(resume) = &self.drawers.resume
            && self.timeline.anchored == resume.anchor.is_some()
            && let DiffTarget::Commit(commit) = &resume.target
        {
            self.history_anchor = resume.anchor.clone();
            self.history_loading = false;
            self.history_generation += 1;
            self.selected_commit = Some(commit.clone());
            if !window.is_some_and(|w| self.resume_ready_review(w, cx)) {
                self.load_changed_files(cx);
            }
        } else {
            self.drawers.resume = None;
            self.load_history(false, cx);
        }
    }

    pub(super) fn resume_history_path(&mut self, cx: &App) -> Option<PathBuf> {
        if self.page != Page::History {
            return None;
        }
        let pos = self.drawers.resume.as_mut()?;
        if !matches!(&pos.target, DiffTarget::Commit(id) if self.selected_commit.as_ref() == Some(id))
            || !self.compared_files.contains(&pos.path)
        {
            self.drawers.resume = None;
            return None;
        }
        let path = pos.path.clone();
        self.comparison.expanded.clone_from(&pos.tree.expanded);
        self.review_scroll = pos.tree.scroll.clone();
        self.rebuild_review_tree(cx);
        Some(path)
    }

    pub(super) fn restore_history_block(&mut self) {
        if self.page == Page::History
            && let Some(pos) = self.drawers.resume.take()
            && matches!(&pos.target, DiffTarget::Commit(id) if self.selected_commit.as_ref() == Some(id))
            && self.selected.as_ref() == Some(&pos.path)
            && self.display.target.as_ref() == Some(&pos.target)
        {
            self.restore_review_viewport(pos.viewport);
        }
    }

    // Read the projected rows after painting. Input observers see the layout
    // before a jump, and scrolling alone never changes the hidden caret.
    pub(super) fn sync_preview_outline(
        view: &gpui::WeakEntity<Self>,
        area: Bounds<Pixels>,
        cx: &mut App,
    ) {
        use gpui_component::input::RopeExt;
        let Some(view) = view.upgrade() else { return };
        let s = view.read(cx);
        if s.tools.editing || !s.settings.outline_open || s.drawers.outline.is_empty() {
            return;
        }
        let reader = s.reader.read(cx);
        let row_at = |y| {
            let offset = reader.index_for_mouse_position(point(area.left(), y));
            reader.text().offset_to_point(offset).row
        };
        let first = row_at(area.top() + px(1.));
        let cursor = reader.cursor_position().line as usize;
        let row = if (first..=row_at(area.bottom() - px(1.))).contains(&cursor) {
            cursor
        } else {
            first
        };
        let previous = s.drawers.preview_row.unwrap_or(cursor);
        if s.drawers.current(previous) != s.drawers.current(row) {
            cx.defer(move |cx| {
                view.update(cx, |s, cx| {
                    s.drawers.preview_row = Some(row);
                    s.drawers.follow(row);
                    cx.notify();
                });
            });
        }
    }

    pub(super) fn refresh_outline(&mut self) {
        if !self.content_loaded
            || self.page != Page::Code
            || (!self.settings.outline_open && !self.go_gutter() && !self.sticky_enabled())
        {
            self.drawers.clear_outline();
            return;
        }
        self.drawers.cancel_outline_work();
        self.drawers.outline_updating = true;
        self.drawers.outline_message = tr("正在解析文件…").into();
        if self.tools.modified {
            // Keep the last good list. Neither the project index nor Go's
            // cross-file markers should ever see an unsaved editor snapshot.
            self.drawers.outline_due = Some(Instant::now() + Duration::from_millis(400));
        } else {
            self.refresh_go_markers();
            self.submit_outline(self.content.clone());
        }
    }

    pub(super) fn poll_outline(&mut self, cx: &App) {
        if let Some(due) = self.drawers.outline_due
            && (Instant::now() >= due || self.drawers.pending_symbol.is_some())
            && self.page == Page::Code
            && self.content_loaded
            && self.tools.modified
        {
            self.drawers.outline_due = None;
            self.submit_outline(self.reader.read(cx).value().to_string());
        }
    }

    fn submit_outline(&mut self, text: String) {
        let Some(id) = self
            .selected
            .as_ref()
            .and_then(|p| self.reading.sources.get(p))
            .cloned()
        else {
            self.drawers.clear_outline();
            return;
        };
        let key = self.session.key();
        self.drawers.outline_token = Arc::default();
        let stop = self.drawers.outline_token.clone();
        let tx = self.sender.clone();
        std::thread::spawn(move || {
            let result = navigation::outline_snapshot(&id, text, &stop);
            if !stop.load(Ordering::Relaxed) {
                let _ = tx.send(Response::Outline(key, stop, result));
            }
        });
    }

    pub(super) fn accept_outline(
        &mut self,
        result: anyhow::Result<navigation::OutlineSnapshot>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.drawers.clear_outline();
                self.drawers.outline_message = error.to_string();
                return;
            }
        };
        self.drawers.outline_updating = false;
        self.drawers.outline_message.clear();
        let requested = self.drawers.pending_symbol;
        let jump = self.drawers.replace_outline(snapshot);
        if std::mem::take(&mut self.drawers.reset_outline_filter) {
            self.outline_query
                .update(cx, |q, cx| q.set_value("", w, cx));
        }
        let query = self.outline_query.read(cx).value();
        self.drawers.filter_outline(&query);
        self.drawers
            .follow(self.reader.read(cx).cursor_position().line as usize);
        if self.page == Page::Code
            && self.settings.outline_open
            && self.dialog == Dialog::None
            && self.overlay == Overlay::None
        {
            match requested {
                Some(PendingSymbol::FirstMatch) => {
                    if let Some(index) = self.drawers.first_matching_symbol(&query) {
                        self.activate_outline(index, w, cx);
                    }
                }
                Some(PendingSymbol::Row(_)) => {
                    if let Some(index) = jump {
                        self.activate_outline(index, w, cx);
                    } else {
                        self.status = tr("大纲已更新，原符号无法唯一定位，请重新选择").into();
                    }
                }
                None => {}
            }
        }
    }

    pub(super) fn open_drawer(&mut self, outline: bool, open: bool, cx: &mut Context<Self>) {
        if outline {
            if self.settings.outline_open != open {
                self.settings.outline_open = open;
                self.drawers.pending_symbol = None;
                if !self.go_gutter()
                    || (open
                        && self.drawers.outline.is_empty()
                        && self.drawers.outline_message.is_empty())
                {
                    self.refresh_outline();
                }
                if open {
                    self.drawers
                        .follow(self.reader.read(cx).cursor_position().line as usize);
                }
                self.save_settings();
            }
        } else if matches!(self.page, Page::Changes | Page::Stashes) {
            self.settings.history_open = open;
            self.save_settings();
            if self.drawers.browsing != open {
                self.drawers.browsing = open;
                if open {
                    if self.drawers.history_error
                        || self.timeline.scope.is_none()
                        || self.timeline.anchored
                    {
                        self.load_history(false, cx);
                    }
                } else {
                    self.history_generation += 1;
                    self.history_loading = false;
                }
            }
        } else if !open && self.page == Page::History {
            self.settings.history_open = false;
            self.save_settings();
            self.nav(self.return_page, cx);
        }
        cx.notify()
    }
    pub(super) fn history_visible(&self) -> bool {
        self.page == Page::History
            || (matches!(self.page, Page::Changes | Page::Stashes) && self.drawers.browsing)
    }
    fn toggle_section(&mut self, drag: Drag, open: bool, cx: &mut Context<Self>) {
        if drag.stash {
            if !open {
                self.reveal_stash = false;
                if self.page == Page::Stashes {
                    self.nav(Page::Changes, cx);
                }
            }
            self.settings.stash_open = open;
            self.save_settings();
            cx.notify();
        } else {
            self.open_drawer(drag.outline, open, cx);
        }
    }

    // Keep both headers visible. Interpolate between the solo and shared
    // layouts so opening one list never jumps the other to its final height.
    fn git_heights(&self, history: f32, stash: f32) -> (f32, f32) {
        let pane = self.drawers.pane_height;
        let available = (self.drawers.height_limit(false) - 2. * BAR).max(0.);
        let shared = if pane > 0. {
            let files = (pane * 0.36).clamp(149., 320.);
            available.min((pane - files - 2. * BAR).max(0.))
        } else {
            available
        };
        let history_height = self.settings.history_height.max(MIN_HISTORY);
        let stash_height = self.settings.stash_height.clamp(48., 3000.).min(shared);
        let both_stash = stash_height.min((shared - 100.).max(shared * 0.35));
        let both_history = history_height.min(shared - both_stash);
        (
            history * ((1. - stash) * history_height.min(available) + stash * both_history),
            stash * ((1. - history) * stash_height + history * both_stash),
        )
    }

    fn rendered_git_heights(&self) -> (f32, f32) {
        let [history, _, stash] = self.drawers.fractions;
        self.git_heights(history, stash)
    }

    pub(super) fn compact_git(&self) -> bool {
        if !self.history_visible() && !self.settings.stash_open {
            return false;
        }
        let (h, s) = self.git_heights(
            f32::from(self.history_visible()),
            f32::from(self.settings.stash_open),
        );
        self.drawers.compact_history(h + s)
    }

    pub(super) fn compact_git_layout(&self) -> bool {
        // A collapse may still be using the space needed by the commit box.
        let (h, s) = self.rendered_git_heights();
        self.compact_git() || (h + s > 0. && self.drawers.compact_history(h + s))
    }
    pub(super) fn drag_drawer(&mut self, y: Pixels, release: bool, cx: &mut Context<Self>) {
        let Some(mut drag) = self.drawers.drag else {
            return;
        };
        let target = drag.target(y.into());
        self.drawers.drag = (!release).then_some(drag);
        let Some(value) = target else {
            if release {
                self.toggle_section(drag, !drag.opened, cx)
            }
            return;
        };
        if value < 65. && release {
            self.toggle_section(drag, false, cx);
            return;
        }
        if !drag.opened && value < 10. {
            return;
        }
        let value = value.min(self.drawers.height_limit(drag.outline) - BAR);
        if drag.stash {
            self.settings.stash_height = value.clamp(48., 3000.);
        } else if drag.outline {
            self.settings.outline_height = value.clamp(105., 900.);
        } else {
            self.settings.history_height = value.clamp(MIN_HISTORY, 3000.);
        }
        if !drag.opened {
            self.toggle_section(drag, true, cx);
        }
        if release {
            self.save_settings()
        }
        cx.notify()
    }
    pub(super) fn drawer(&self, stash: bool, cx: &mut Context<Self>) -> AnyElement {
        let outline = self.page == Page::Code;
        let [_, outline_fraction, _] = self.drawers.fractions;
        let rendered = if stash {
            self.drawers.stash_rendered.clone()
        } else {
            self.drawers.rendered.clone()
        };
        let (title, open, height, count) = if outline {
            (
                tr("文件大纲"),
                self.settings.outline_open,
                self.settings
                    .outline_height
                    .clamp(100., 3000.)
                    .min(self.drawers.height_limit(true) - BAR)
                    * outline_fraction,
                self.drawers.outline.len(),
            )
        } else if stash {
            (
                tr("贮藏"),
                self.settings.stash_open,
                self.rendered_git_heights().1,
                self.snapshot.as_ref().map_or(0, |s| s.stashes.len()),
            )
        } else {
            (
                tr("提交历史"),
                self.history_visible(),
                self.rendered_git_heights().0,
                self.history.len(),
            )
        };
        let mut outline_count = match self.drawers.matched_symbols {
            Some(hits) => format!("{hits}/{count}"),
            None => count.to_string(),
        };
        if self.drawers.outline_truncated {
            outline_count.push_str(tr("+ · 已达上限"));
        }
        let extra = if !outline && self.history_more {
            "+"
        } else {
            ""
        };
        // Stretch to the pane. Percentage widths can resolve to the filter's
        // intrinsic width before the resizable split has a definite size.
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
            .relative()
            .max_h(relative(if outline { 0.68 } else { 0.82 }))
            .h(px(BAR + height))
            .child(
                canvas(
                    move |rect, _, _| rendered.set((f32::from(rect.size.height) - BAR).max(0.)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .debug_selector(|| if stash { "stash-drawer" } else { "drawer" }.into())
                    .id(if stash {
                        "stash-toggle"
                    } else {
                        "drawer-toggle"
                    })
                    .when(open && outline && self.drawers.outline_truncated, |d| {
                        d.tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(tr(
                                "语法分析已达上限，筛选仅覆盖已解析的符号",
                            ))
                            .build(w, cx)
                        })
                    })
                    .w_full()
                    .h(px(35.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .cursor(CursorStyle::ResizeUpDown)
                    .text_xs()
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(relative(0.4))
                            .w(relative(0.2))
                            .h(px(3.))
                            .rounded_full()
                            .bg(cx.theme().muted_foreground.opacity(0.38)),
                    )
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(
                        gpui_component::Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronUp
                        })
                        .small(),
                    )
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .when(open && outline && self.tools.modified, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "outline-unsaved".into())
                                .text_color(cx.theme().muted_foreground)
                                .child(tr("未保存")),
                        )
                    })
                    .child(
                        div()
                            .when(open && outline, |d| {
                                d.debug_selector(|| format!("outline-count-{outline_count}"))
                            })
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .text_color(cx.theme().muted_foreground)
                            .child(if stash {
                                tf!("{count} 条", "{count}")
                            } else if outline {
                                if open { outline_count } else { String::new() }
                            } else {
                                let branch = if self.history_anchor.is_some() {
                                    tr("行历史")
                                } else {
                                    self.timeline
                                        .branch
                                        .as_deref()
                                        .map(branches::short)
                                        .unwrap_or(tr("全部分支"))
                                };
                                if open {
                                    tf!(
                                        "{count}{extra} 条 · {branch}",
                                        "Commits: {count}{extra} · {branch}"
                                    )
                                } else {
                                    branch.to_owned()
                                }
                            }),
                    )
                    .when(stash, |d| d.children(self.stash_controls(cx)))
                    .when(!outline && !stash && open, |d| {
                        d.child(
                            Button::new("reload-history")
                                .ghost()
                                .xsmall()
                                .icon(refresh_icon())
                                .tooltip(tr("从最新提交重新加载"))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.history_anchor = None;
                                    s.drawers.resume = None;
                                    s.load_history(false, cx)
                                })),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, w, _| {
                            if !outline && !stash {
                                s.history_focus.focus(w);
                            }
                            s.drawers.drag = Some(Drag {
                                outline,
                                stash,
                                origin: e.position.y.into(),
                                height: if stash {
                                    s.drawers.stash_rendered.get()
                                } else {
                                    s.drawers.rendered.get()
                                },
                                opened: open,
                                moved: false,
                            });
                        }),
                    ),
            )
            .when(height > 0., |d| {
                let content = div().flex().flex_col().flex_1().min_h_0().overflow_hidden();
                d.child(if stash {
                    content
                        .relative()
                        .child(self.stash_rows(cx))
                        .when(!open, |d| d.child(div().absolute().inset_0().occlude()))
                } else if outline {
                    content
                        .when(
                            !self.drawers.outline.is_empty()
                                || !self.outline_query.read(cx).value().is_empty(),
                            |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| "outline-filter".into())
                                        .flex_shrink_0()
                                        .px_1()
                                        .pb_1()
                                        .child(
                                            Input::new(&self.outline_query).small().cleanable(true),
                                        ),
                                )
                            },
                        )
                        .child(
                            div()
                                .debug_selector(|| "outline-list".into())
                                .flex_1()
                                .min_h_0()
                                .child(self.outline_rows(cx)),
                        )
                } else {
                    content
                        .child(self.log_filters(cx))
                        .child(self.history_rows(cx))
                })
            })
            .into_any_element()
    }
    pub(super) fn sticky_enabled(&self) -> bool {
        self.settings.sticky_symbols
            && self.rendered.is_none()
            && !self.editing_conflict
            && self
                .selected
                .as_deref()
                .is_some_and(|p| !media::markdown(p) && alula_code::supports_folding(p))
    }

    fn activate_outline(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.drawers.outline.get(index) else {
            return;
        };
        if self.drawers.outline_updating {
            // Resolve a click made during debounce against the next snapshot.
            self.drawers.pending_symbol = Some(PendingSymbol::Row(index));
            self.poll_outline(cx);
            return;
        }
        let target = item.target.clone();
        if self.can_reuse_source(&target) {
            self.jump_in_source(&target, true, w, cx);
        } else if self.tools.modified
            && self.page == Page::Code
            && self.content_loaded
            && !self.editing_conflict
            && self
                .selected
                .as_ref()
                .and_then(|p| self.reading.sources.get(p))
                == Some(&target.source)
        {
            let text = self.reader.read(cx).value();
            if !target.verify(&text) {
                return;
            }
            let Some(offset) = target.position.offset(&text) else {
                return;
            };
            // A draft position does not belong in saved-file history. Move only
            // the live caret, keeping the editor's buffer and undo stack intact.
            self.reveal_reader_position(reading::cursor(&text, offset), w, cx);
        }
    }

    pub(super) fn outline_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key, "enter" | "escape")
            || !self.outline_query.read(cx).focus_handle(cx).is_focused(w)
            || self
                .outline_query
                .update(cx, |q, cx| q.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        let query = self.outline_query.read(cx).value();
        if key == "escape" {
            self.drawers.pending_symbol = None;
            if query.trim().is_empty() {
                self.reader.update(cx, |r, cx| r.focus(w, cx));
            } else {
                self.outline_query
                    .update(cx, |q, cx| q.set_value("", w, cx));
            }
        } else if self.drawers.outline_updating {
            self.drawers.pending_symbol = Some(PendingSymbol::FirstMatch);
            self.poll_outline(cx);
        } else if let Some(index) = self.drawers.first_matching_symbol(&query) {
            self.activate_outline(index, w, cx);
        }
        true
    }

    fn outline_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.drawers.visible.is_empty() {
            return div()
                .p_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(if self.selected.is_none() {
                    tr("未打开文件").to_owned()
                } else if !self.drawers.outline.is_empty() {
                    tr("没有匹配的符号").to_owned()
                } else if self.drawers.outline_message.is_empty() {
                    tr("当前文件没有可显示的符号").to_owned()
                } else {
                    self.drawers.outline_message.clone()
                })
                .into_any_element();
        }
        let row = self
            .drawers
            .preview_row
            .filter(|_| self.rendered.is_some() && !self.tools.editing)
            .unwrap_or_else(|| self.reader.read(cx).cursor_position().line as usize);
        let active = self.drawers.current(row);
        uniform_list(
            "outline-rows",
            self.drawers.visible.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|index| {
                        let i = *s.drawers.visible.get(index)?;
                        let item = s.drawers.outline.get(i)?;
                        let pos = item.target.position;
                        let num = pos.row + 1;
                        let label = item.label.clone();
                        let children = s
                            .drawers
                            .outline
                            .get(i + 1)
                            .is_some_and(|next| next.parent == Some(i));
                        let filtering = !s.outline_query.read(cx).value().trim().is_empty();
                        let folded = s.drawers.folded.contains(&i);
                        let mut depth = 0;
                        let mut parent = item.parent;
                        while let Some(p) = parent {
                            depth += 1;
                            parent = s.drawers.outline[p].parent;
                        }
                        let saved = !s.tools.modified && s.bookmark_at(pos.row).is_some();
                        Some(
                            div()
                                .id(("outline", i))
                                .debug_selector(|| format!("outline-{i}"))
                                .w_full()
                                .h(px(28.))
                                .pl(px(4. + depth.min(6) as f32 * 14.))
                                .pr_2()
                                .rounded_md()
                                .flex()
                                .gap_1()
                                .items_center()
                                .cursor_pointer()
                                .text_xs()
                                .hover(|d| d.bg(cx.theme().accent))
                                .when(active == Some(i), |d| {
                                    d.bg(cx.theme().primary.opacity(0.12))
                                })
                                .child(div().w(px(18.)).flex_shrink_0().when(children, |d| {
                                    d.child(
                                        Button::new(("outline-fold", i))
                                            .debug_selector(move || format!("outline-fold-{i}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(if folded && !filtering {
                                                IconName::ChevronRight
                                            } else {
                                                IconName::ChevronDown
                                            })
                                            .disabled(filtering)
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                cx.stop_propagation();
                                                if !s.drawers.folded.remove(&i) {
                                                    s.drawers.folded.insert(i);
                                                }
                                                s.drawers.filter_outline("");
                                                cx.notify();
                                            })),
                                    )
                                }))
                                .child(symbol_mark(item.kind, cx))
                                .when(saved, |d| {
                                    d.child(div().text_color(cx.theme().primary).child("★"))
                                })
                                .child(
                                    div()
                                        .when(active == Some(i), |d| {
                                            d.debug_selector(|| format!("outline-active-{i}"))
                                        })
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(num.to_string()),
                                )
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.activate_outline(i, w, cx);
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |s, _, w, cx| {
                                        if !s.drawers.outline_updating {
                                            s.show_source_menu(pos, w, cx)
                                        }
                                    }),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.drawers.outline_scroll.clone())
        .size_full()
        .into_any_element()
    }
    pub(super) fn pick_commit(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.history.get(i) {
            self.drawers.resume = None;
            if self.unsaved_edits(cx) {
                return;
            }
            self.selected_commit = Some(c.id.clone());
            if matches!(self.page, Page::Changes | Page::Stashes) {
                if self.page == Page::Changes {
                    self.drawers.changes_path = self.selected.clone();
                }
                self.drawers.from_list = true;
                self.nav(Page::History, cx);
            } else {
                self.load_changed_files(cx);
            }
        }
    }
    pub(super) fn move_history(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if matches!(self.page, Page::Changes | Page::Stashes)
            && !self.history.is_empty()
            && matches!(key, "home" | "up" | "down" | "enter" | "end")
        {
            let i = if key == "end" {
                self.history.len() - 1
            } else {
                0
            };
            self.drawers
                .history_scroll
                .scroll_to_item(i, ScrollStrategy::Center);
            self.pick_commit(i, cx);
            return true;
        }
        let Some(current) = self
            .history
            .iter()
            .position(|c| Some(&c.id) == self.selected_commit.as_ref())
        else {
            return false;
        };
        let last = self.history.len() - 1;
        let i = match key {
            "home" => 0,
            "end" => last,
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(last),
            "pageup" => current.saturating_sub(6),
            "pagedown" => (current + 6).min(last),
            _ => return false,
        };
        self.drawers
            .history_scroll
            .scroll_to_item(i, ScrollStrategy::Center);
        if i != current {
            self.pick_commit(i, cx)
        }
        true
    }
    fn history_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.history.is_empty() {
            let label = if self.history_loading {
                tr("正在读取提交…")
            } else if self.drawers.history_error {
                tr("无法读取历史，请刷新")
            } else {
                if self.timeline.query.is_empty() {
                    tr("尚无提交")
                } else {
                    tr("没有匹配的提交")
                }
            };
            return div().text_xs().p_3().child(label).into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .track_focus(&self.history_focus)
            .child(
                uniform_list(
                    "history",
                    self.history.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, w, cx| {
                        if range.end + 8 >= s.history.len() && s.history_more && !s.history_loading
                        {
                            cx.defer_in(w, |s, _, cx| {
                                if s.history_visible() {
                                    s.load_history(true, cx)
                                }
                            });
                        }
                        range.map(|i| s.history_row(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .map(|list| {
                    viewport::scroll_list("history-scroll", list, &self.drawers.history_scroll)
                })
                .flex_1(),
            )
            .when(self.history_loading, |d| {
                d.child(div().text_xs().p_1().child(tr("正在读取更早提交…")))
            })
            .into_any_element()
    }
}

fn symbol_style(kind: navigation::OutlineKind, cx: &App) -> (&'static str, Hsla) {
    use navigation::OutlineKind::*;
    let (glyph, hue) = match kind {
        Heading(depth) => (
            ["H", "H1", "H2", "H3", "H4", "H5", "H6"][usize::from(depth)],
            0.6,
        ),
        Variable => ("V", 0.56),
        Constant => ("C", 0.08),
        Type => ("T", 0.75),
        Struct => ("S", 0.72),
        Interface => ("I", 0.45),
        Method => ("M", 0.52),
        Namespace => ("N", 0.80),
        Function => ("F", 0.61),
        Field => ("·", 0.34),
    };
    let color = hsla(
        hue,
        0.64,
        if cx.theme().is_dark() { 0.71 } else { 0.39 },
        1.,
    );

    (glyph, color)
}
fn symbol_mark(kind: navigation::OutlineKind, cx: &App) -> Div {
    let (glyph, color) = symbol_style(kind, cx);
    div()
        .text_color(color)
        .font_weight(FontWeight::SEMIBOLD)
        .min_w(px(13.))
        .flex_shrink_0()
        .child(glyph)
}

#[cfg(test)]
mod tests {
    use super::Drag;
    #[test]
    fn maximum_size_leaves_a_usable_file_list_even_in_a_short_window() {
        let drawers = super::Drawers {
            pane_height: 500.,
            ..Default::default()
        };
        assert_eq!(drawers.height_limit(false), 351.);
        assert!(drawers.compact_history(500.));
        assert!(drawers.compact_history(super::MIN_HISTORY));
        let tall = super::Drawers {
            pane_height: 740.,
            ..Default::default()
        };
        assert!(!tall.compact_history(super::MIN_HISTORY));
    }

    #[test]
    fn drag_uses_visible_height_and_returning_to_origin_is_not_a_click() {
        let mut drag = Drag {
            outline: false,
            stash: false,
            origin: 350.,
            height: 420.,
            opened: true,
            moved: false,
        };
        assert_eq!(drag.target(348.), None);
        assert_eq!(drag.target(110.), Some(660.));
        assert_eq!(drag.target(350.), Some(420.));
        assert_eq!(drag.target(750.), Some(20.));
    }
}
