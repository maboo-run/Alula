use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::input::RopeExt;
use navigation::{Evidence, SourceId, Target};

const REFRESH_AFTER: Duration = Duration::from_secs(20);
const RESULT_TTL_WITHOUT_QUERY_EXPIRY: Duration = Duration::from_secs(5 * 60);

// Undo must not resurrect an expired query or text from another project.
pub(super) fn replace_input(
    input: &Entity<InputState>,
    text: impl Into<SharedString>,
    w: &mut Window,
    cx: &mut App,
) {
    input.update(cx, |state, cx| {
        state.set_value(text, w, cx);
        state.reset_history();
    });
}

#[derive(PartialEq, Eq)]
struct SearchKey {
    project: Option<PathBuf>,
    query: String,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    scope: String,
    indexed: bool,
    scan_file_mib: u32,
}

// Share one bounded result page. Reopening still reads the selected file
// from disk and checks its revision before navigation.
pub(super) struct RecentSearch {
    key: SearchKey,
    when: Instant,
    hits: Arc<[SearchHit]>,
    paths: usize,
    symbols: usize,
    selected: usize,
    summary: String,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Definition,
    Test,
    Mock,
    Call,
    Comment,
}
impl Category {
    const ALL: [Self; 5] = [
        Self::Definition,
        Self::Test,
        Self::Mock,
        Self::Call,
        Self::Comment,
    ];
    fn label(self) -> &'static str {
        [tr("定义"), tr("测试"), "Mock", tr("调用"), tr("注释")][self as usize]
    }
    fn id(self) -> &'static str {
        [
            "filter-definition",
            "filter-test",
            "filter-mock",
            "filter-call",
            "filter-comment",
        ][self as usize]
    }
    fn bit(self) -> u8 {
        1 << self as u8
    }
    fn color(self, dark: bool) -> Hsla {
        let (light, night) = [
            (0x1d4ed8, 0x93c5fd),
            (0x166534, 0x86efac),
            (0x7e22ce, 0xd8b4fe),
            (0x0e6375, 0x67e8f9),
            (0x92400e, 0xfcd68d),
        ][self as usize];
        rgb(if dark { night } else { light }).into()
    }
    fn mask(hit: &SearchHit) -> u8 {
        use alula_code::HitKind;
        let role = match navigation::Role::for_path(&hit.path) {
            Some(navigation::Role::Mock) => Self::Mock.bit(),
            Some(navigation::Role::Test) => Self::Test.bit(),
            _ => 0,
        };
        role | match hit.kind {
            HitKind::Definition => Self::Definition.bit(),
            HitKind::Comment => Self::Comment.bit(),
            HitKind::Reference if role == 0 => Self::Call.bit(),
            _ => 0,
        }
    }
}
fn category_badges(mask: u8, i: usize, cx: &App) -> impl Iterator<Item = Div> {
    let dark = cx.theme().is_dark();
    Category::ALL
        .into_iter()
        .filter(move |c| c.bit() & mask != 0)
        .map(move |c| {
            let color = c.color(dark);
            div()
                .debug_selector(|| format!("badge-{}-{i}", c.id()))
                .flex_shrink_0()
                .px_1()
                .rounded_sm()
                .text_color(color)
                .bg(color.opacity(0.09))
                .child(c.label())
        })
}

#[derive(Default)]
struct Filters {
    // The background refresh can invalidate the reopen cache while its
    // original page is still displayed.
    hits: Arc<[SearchHit]>,
    paths: usize,
    symbols: usize,
    summary: String,
    selected: u8,
    masks: Vec<u8>,
    counts: [usize; 5],
}
impl Filters {
    fn new(cache: &RecentSearch) -> Self {
        let mut state = Self {
            hits: cache.hits.clone(),
            paths: cache.paths,
            symbols: cache.symbols,
            summary: cache.summary.clone(),
            ..Default::default()
        };
        for hit in cache.hits.iter() {
            let mask = Category::mask(hit);
            state.masks.push(mask);
            for c in Category::ALL {
                state.counts[c as usize] += usize::from(mask & c.bit() != 0);
            }
        }
        state
    }
}
#[derive(Default)]
pub(super) struct LookupState {
    filters: Filters,
    pub review: Option<review_code::Snapshot>,
    pub symbol_hits: usize,
    pub highlight: Option<(find::Pattern, Option<usize>)>,
    pub error: Option<String>,
    pub markdown: Option<media::Rendered>,
    pub loading: bool,
    pub reused: bool,
    pub pending_preview: Option<SourceId>,
    pub open_when_ready: bool,
    pub path_hits: usize,
    pub(super) cache: Option<alula_code::SearchCache>,
    trail: Vec<Target>,
    position: usize,
}

impl LookupState {
    fn reset(&mut self) {
        // Input changes clear the result page but can refine this search.
        *self = Self {
            cache: self.cache.take(),
            ..Default::default()
        };
    }
    fn can_travel(&self, back: bool) -> bool {
        self.pending_preview.is_none()
            && if back {
                self.position > 0
            } else {
                self.position + 1 < self.trail.len()
            }
    }
}

impl Workspace {
    pub(super) fn new_preview(window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("text")
                .line_number(false)
                .soft_wrap(false)
        })
    }

    fn preview_position(&self, offset: usize, cx: &App) -> navigation::Position {
        let p = self.preview.read(cx).text().offset_to_point(offset);
        navigation::Position {
            row: p.row,
            byte: p.column,
        }
    }

    fn remember_preview(&mut self, offset: usize, cx: &App) {
        if self.reading.preview.is_some()
            && self.lookup.markdown.is_none()
            && self.lookup.position < self.lookup.trail.len()
        {
            self.lookup.trail[self.lookup.position].position = self.preview_position(offset, cx);
        }
    }

    fn branch_preview(&mut self, offset: usize, cx: &App) {
        self.remember_preview(offset, cx);
        self.lookup.trail.truncate(self.lookup.position + 1);
        self.lookup.position = self.lookup.trail.len();
    }

    pub(super) fn record_preview_move(&mut self, previous: usize, cx: &mut Context<Self>) {
        let offset = self.preview.read(cx).cursor();
        if previous != offset
            && self.lookup.pending_preview.is_none()
            && self.lookup.markdown.is_none()
            && let Some(mut target) = self.reading.preview.clone()
        {
            // The input already moved the caret. Keep this in the preview's
            // own history without reloading the file or touching editor tabs.
            target.position = self.preview_position(offset, cx);
            self.branch_preview(previous, cx);
            self.preview_ready(target, cx);
            cx.notify();
        }
    }

    pub(super) fn extend_preview_move(&mut self, offset: usize, cx: &mut Context<Self>) -> bool {
        let i = self.lookup.position;
        if i == 0 || i + 1 != self.lookup.trail.len() || self.lookup.pending_preview.is_some() {
            return false;
        }
        let position = self.preview_position(offset, cx);
        let Some(target) = &mut self.reading.preview else {
            return false;
        };
        target.position = position;
        self.lookup.trail[i].position = position;
        // A run of arrow keys that returns to its start is a single no-op.
        let moved = self.lookup.trail[i - 1] != *target;
        if !moved {
            let target = target.clone();
            self.lookup.trail.pop();
            self.lookup.position -= 1;
            self.preview_ready(target, cx);
        }
        cx.notify();
        moved
    }

    pub(super) fn follow_preview(&mut self, t: Target, cx: &mut Context<Self>) {
        self.branch_preview(self.preview.read(cx).cursor(), cx);
        self.preview_source(t.source.clone(), Some(t), None, cx);
    }

    pub(super) fn preview_travel(&mut self, back: bool, cx: &mut Context<Self>) {
        if !self.lookup.can_travel(back) {
            return;
        }
        self.remember_preview(self.preview.read(cx).cursor(), cx);
        if back {
            self.lookup.position -= 1;
        } else {
            self.lookup.position += 1;
        }
        let t = self.lookup.trail[self.lookup.position].clone();
        self.preview_source(t.source.clone(), Some(t), None, cx);
    }

    pub(super) fn preview_ready(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.lookup.position == self.lookup.trail.len() {
            self.lookup.trail.push(target.clone());
            if self.lookup.trail.len() > 80 {
                self.lookup.trail.remove(0);
                self.lookup.position -= 1;
            }
        }
        if self.lookup.review.is_some() {
            self.status.clear();
        } else if self.lookup.trail.len() > 1 {
            self.status = tf!(
                "{} 条结果 · 预览第 {} / {} 步",
                "Results: {} · Preview step {} of {}",
                self.search_hits.len(),
                self.lookup.position + 1,
                self.lookup.trail.len()
            );
        } else if let Some(cache) = &self.recent_search
            && Arc::ptr_eq(&cache.hits, &self.search_hits)
        {
            self.status.clone_from(&cache.summary);
        }
        if let Some((_, current)) = &mut self.lookup.highlight {
            *current = (self.lookup.position == 0 && self.reading.hit >= self.lookup.path_hits)
                .then(|| self.preview.read(cx).cursor());
        }
        self.reading.preview = Some(target);
        self.lookup.pending_preview = None;
        if self.lookup.open_when_ready {
            self.confirm_preview(cx);
        }
    }

    pub(super) fn pick_result(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.search_hits.get(i).cloned() else {
            return;
        };
        let Some(root) = &self.root else { return };
        let Ok(id) = SourceId::project(root, &hit.path) else {
            return;
        };
        self.lookup.trail.clear();
        self.lookup.position = 0;
        self.reading.hit = i;
        if let Some(cache) = &mut self.recent_search
            && Arc::ptr_eq(&cache.hits, &self.search_hits)
        {
            cache.selected = i;
        }
        self.reading
            .search_scroll
            .scroll_to_item(i, ScrollStrategy::Center);
        self.preview_source(id, None, Some(hit), cx)
    }
    fn preview_source(
        &mut self,
        source: SourceId,
        target: Option<Target>,
        hit: Option<SearchHit>,
        cx: &mut Context<Self>,
    ) {
        self.reading.invalidate();
        if self
            .reading
            .preview
            .as_ref()
            .is_none_or(|p| p.source != source)
        {
            self.lookup.markdown = None;
            self.reading.preview = None;
        }
        if let Some(pic) = self.preview_picture.take() {
            self.retired_images.push(pic.image);
        }
        self.reading.preview_generation += 1;
        let seq = self.reading.preview_generation;
        let g = self.repo_generation;
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        self.lookup.open_when_ready = false;
        self.lookup.pending_preview = Some(source.clone());
        if target.is_some() {
            self.lookup.reused = false;
        }
        let symbol = (self.lookup.path_hits..self.lookup.path_hits + self.lookup.symbol_hits)
            .contains(&self.reading.hit);
        let format = media::Format::from(&self.settings);
        let markdown = self.settings.markdown_preview && media::markdown(source.path());
        let path_hit = self.reading.hit < self.lookup.path_hits;
        if media::supported(source.path()) {
            std::thread::spawn(move || {
                let _ = tx.send(Response::PreviewPicture(
                    g,
                    seq,
                    media::load(&source, 1, true),
                ));
                let _ = wake.try_send(());
            });
            cx.notify();
            return;
        }
        let snapshot = self
            .lookup
            .review
            .as_ref()
            .filter(|s| s.source == source)
            .map(|s| s.text.clone());
        let reader_bytes = self.reader_file_limit();
        std::thread::spawn(move || {
            let result = (|| {
                let text = if let Some(text) =
                    snapshot.filter(|text| target.as_ref().is_some_and(|t| t.verify(text)))
                {
                    text.to_string()
                } else {
                    source.read(reader_bytes)?
                };
                let target = if let Some(t) = target {
                    anyhow::ensure!(t.verify(&text), tr("源码已修改，请重新查询"));
                    t
                } else {
                    let hit = hit.unwrap();
                    let revision = navigation::Revision::of(&text);
                    anyhow::ensure!(
                        hit.revision.is_none_or(|r| r == revision),
                        tr("搜索结果已过期")
                    );
                    let position = if symbol {
                        navigation::Position {
                            row: hit.line.saturating_sub(1),
                            byte: hit.column.saturating_sub(1),
                        }
                    } else {
                        navigation::Position::from_search(&text, hit.line, hit.column).ok_or_else(
                            || {
                                anyhow::anyhow!(if path_hit {
                                    tr("行号或列号超出文件范围")
                                } else {
                                    tr("搜索结果已过期")
                                })
                            },
                        )?
                    };
                    anyhow::ensure!(position.offset(&text).is_some(), tr("搜索结果已过期"));
                    Target {
                        role: navigation::Role::Usage,
                        position,
                        source,
                        revision,
                        evidence: if path_hit && hit.line == 1 && hit.column == 1 {
                            Evidence::File
                        } else {
                            Evidence::Spelling
                        },
                        line: hit.text,
                    }
                };
                let rendered = (markdown && target.evidence == Evidence::File && !text.is_empty())
                    .then(|| format.render(&text));
                Ok((target, text, rendered))
            })();
            let _ = tx.send(Response::Preview(g, seq, result));
            let _ = wake.try_send(());
        });
        cx.notify()
    }
    pub(super) fn confirm_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_picture.is_some()
            && let Some(hit) = self.search_hits.get(self.reading.hit)
        {
            let path = hit.path.clone();
            self.remember_position(cx);
            self.dismiss_search(cx);
            self.open_worktree_line(path, None, cx)
        } else if self.lookup.pending_preview.is_some() || self.lookup.loading {
            self.lookup.open_when_ready = true;
        } else if let Some(mut target) = self.reading.preview.clone() {
            if self.lookup.markdown.is_none() {
                target.position = self.preview_position(self.preview.read(cx).cursor(), cx);
            }
            self.goto_source(target, cx)
        } else if self.search_hits.is_empty() && !self.query.read(cx).value().trim().is_empty() {
            // Return can arrive before the debounce timer.
            self.search(cx);
            self.lookup.open_when_ready = true;
        }
    }
    pub(super) fn preview_title(&self) -> String {
        if let Some(target) = &self.reading.preview {
            return tf!(
                "{}:{} · 只读预览",
                "{}:{} · Read-only preview",
                target.source.display(),
                target.position.row + 1
            );
        }
        if let Some(source) = &self.lookup.pending_preview {
            return if media::markdown(source.path()) {
                source.display()
            } else {
                tr("正在加载预览…").into()
            };
        }
        if self.preview_picture.is_some()
            && let Some(hit) = self.search_hits.get(self.reading.hit)
        {
            return hit.path.display().to_string();
        }
        tr("选择结果查看预览").into()
    }

    fn preview_navigation(&self, cx: &Context<Self>) -> [Button; 2] {
        [
            (
                "preview-back",
                "back",
                tr("预览后退"),
                IconName::ArrowLeft,
                true,
            ),
            (
                "preview-forward",
                "forward",
                tr("预览前进"),
                IconName::ArrowRight,
                false,
            ),
        ]
        .map(|(id, action, label, icon, back)| {
            Button::new(id)
                .debug_selector(move || id.into())
                .icon(icon)
                .xsmall()
                .ghost()
                .tooltip(self.shortcut_runtime.hint(action, label))
                .disabled(!self.lookup.can_travel(back))
                .on_click(cx.listener(move |s, _, _, cx| s.preview_travel(back, cx)))
        })
    }

    pub(super) fn review_file_view(
        &self,
        snapshot: &review_code::Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview = self.reading.preview.as_ref();
        let title = if let Some(t) = preview {
            let version = if t.source == snapshot.source && t.revision == snapshot.revision {
                snapshot.label()
            } else {
                tr("只读")
            };
            format!("{}:{} · {version}", t.source.display(), t.position.row + 1)
        } else {
            self.lookup
                .pending_preview
                .as_ref()
                .unwrap_or(&snapshot.source)
                .display()
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .debug_selector(|| "review-file".into())
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .children(self.preview_navigation(cx))
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(title))
                    .child(
                        Button::new("review-close")
                            .debug_selector(|| "review-close".into())
                            .xsmall()
                            .ghost()
                            .label(if self.editing_conflict {
                                tr("返回合并")
                            } else {
                                tr("返回对比")
                            })
                            .tooltip(tr("返回 · Esc"))
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(preview.is_some(), |d| d.child(self.reader_view(true, cx)))
                    .when(
                        preview.is_none() && self.lookup.pending_preview.is_none(),
                        |d| d.child(self.status.clone()),
                    ),
            )
            .into_any_element()
    }

    fn toggle_category(&mut self, category: Option<Category>, cx: &mut Context<Self>) {
        let filters = &mut self.lookup.filters;
        filters.selected = category.map_or(0, |c| filters.selected ^ c.bit());
        let current = self.search_hits.get(self.reading.hit);
        let mut paths = 0;
        let mut symbols = 0;
        let hits = if filters.selected == 0 {
            paths = filters.paths;
            symbols = filters.symbols;
            filters.hits.clone()
        } else {
            filters
                .hits
                .iter()
                .enumerate()
                .filter_map(|(i, h)| {
                    if filters.masks[i] & filters.selected == 0 {
                        return None;
                    }
                    if i < filters.paths {
                        paths += 1;
                    } else if i < filters.paths + filters.symbols {
                        symbols += 1;
                    }
                    Some(h.clone())
                })
                .collect::<Arc<[_]>>()
        };
        let index = hits.iter().position(|h| Some(h) == current).unwrap_or(0);
        self.lookup.reused = false;
        self.lookup.path_hits = paths;
        self.lookup.symbol_hits = symbols;
        self.search_hits = hits;
        self.status = if filters.selected == 0 {
            filters.summary.clone()
        } else {
            tf!(
                "筛选后 {} / {} 条结果",
                "Filtered results: {} / {}",
                self.search_hits.len(),
                filters.hits.len()
            )
        };
        self.pick_result(index, cx);
        cx.notify();
    }
    fn category_chips(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.lookup.filters;
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .px_3()
            .pb_2()
            .flex_shrink_0()
            .child(
                Button::new("filter-all")
                    .debug_selector(|| "filter-all".into())
                    .small()
                    .ghost()
                    .selected(f.selected == 0)
                    .label(tf!("全部 {}", "All {}", f.masks.len()))
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_category(None, cx))),
            )
            .children(Category::ALL.map(|c| {
                let count = f.counts[c as usize];
                let id = c.id();
                Button::new(id)
                    .debug_selector(|| id.into())
                    .small()
                    .ghost()
                    .selected(f.selected & c.bit() != 0)
                    .disabled(count == 0)
                    .child(
                        div()
                            .text_color(c.color(cx.theme().is_dark()))
                            .child(format!("{} {count}", c.label())),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.toggle_category(Some(c), cx)))
            }))
    }

    pub(super) fn search_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let preview = self.reading.preview.as_ref();
        let card = popover_card(cx)
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "project-query".into())
                            .child(Input::new(&self.query).cleanable(true)),
                    )
                    .child(
                        Button::new("search-case")
                            .debug_selector(|| "search-case".into())
                            .label("Aa")
                            .small()
                            .tooltip(tr("区分代码和符号大小写"))
                            .selected(self.settings.case_sensitive)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.settings.case_sensitive = !s.settings.case_sensitive;
                                s.save_settings();
                                s.search(cx)
                            })),
                    )
                    .child(
                        Button::new("search-word")
                            .debug_selector(|| "search-word".into())
                            .label(tr("全词"))
                            .small()
                            .selected(self.settings.whole_word)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.settings.whole_word = !s.settings.whole_word;
                                s.save_settings();
                                s.search(cx)
                            })),
                    )
                    .child(
                        Button::new("search-regex")
                            .debug_selector(|| "search-regex".into())
                            .label(".*")
                            .small()
                            .tooltip(tr("正则表达式 · 按行搜索正文"))
                            .selected(self.search_regex)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.search_regex = !s.search_regex;
                                s.search(cx)
                            })),
                    )
                    .child(
                        div()
                            .w(relative(0.29))
                            .min_w_0()
                            .debug_selector(|| "search-scope".into())
                            .child(Input::new(&self.search_scope).cleanable(true)),
                    )
                    .child(
                        Button::new("exit-search")
                            .debug_selector(|| "exit-search".into())
                            .icon(IconName::Close)
                            .tooltip(tr("关闭"))
                            .ghost()
                            .small()
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .when(!self.lookup.filters.masks.is_empty(), |d| {
                d.child(self.category_chips(cx))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .w(relative(0.34))
                            .h_full()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(
                                uniform_list(
                                    "hit-list",
                                    self.search_hits.len(),
                                    cx.processor(|s, range: std::ops::Range<usize>, window, cx| {
                                        let width =
                                            f32::from(window.viewport_size().width) * 0.86 * 0.34
                                                - 2. * f32::from(window.rem_size());
                                        let columns = (width
                                            / (f32::from(window.rem_size()) * 0.55))
                                            as usize;
                                        range
                                            .filter_map(|i| {
                                                let hit = s.search_hits.get(i)?;
                                                let tooltip =
                                                    format!("{}:{}", hit.path.display(), hit.line);
                                                let name = hit
                                                    .path
                                                    .file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy();
                                                let folder = hit
                                                    .path
                                                    .parent()
                                                    .filter(|p| !p.as_os_str().is_empty());
                                                let path_hit = i < s.lookup.path_hits;
                                                let mask = Category::mask(hit);
                                                let title = if path_hit {
                                                    let needle = s.query.read(cx).value();
                                                    let marks = name
                                                        .match_indices(needle.as_ref())
                                                        .filter(|(_, text)| !text.is_empty())
                                                        .map(|(i, text)| {
                                                            (i..i + text.len(), result_style())
                                                        });
                                                    StyledText::new(name.to_string())
                                                        .with_highlights(marks)
                                                } else {
                                                    let (text, mark) = centered_title(
                                                        &hit.text,
                                                        hit.matched.clone(),
                                                        columns,
                                                    );
                                                    StyledText::new(text)
                                                        .with_highlights([(mark, result_style())])
                                                };
                                                let detail = if path_hit {
                                                    hit.text.clone()
                                                } else {
                                                    format!("{}:{}", name, hit.line)
                                                };
                                                let detail = folder.map_or_else(
                                                    || detail.clone(),
                                                    |p| format!("{}  ·  {}", detail, p.display()),
                                                );
                                                Some(
                                                    div()
                                                        .id(("hit", i))
                                                        .px_3()
                                                        .py_2()
                                                        .cursor_pointer()
                                                        .when(i == s.reading.hit, |d| {
                                                            d.bg(cx.theme().accent)
                                                        })
                                                        .tooltip(move |w, cx| {
                                                            gpui_component::tooltip::Tooltip::new(
                                                                tooltip.clone(),
                                                            )
                                                            .build(w, cx)
                                                        })
                                                        .child(
                                                            div()
                                                                .debug_selector(|| {
                                                                    format!("result-title-{i}")
                                                                })
                                                                .text_sm()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .truncate()
                                                                .child(title),
                                                        )
                                                        .child(
                                                            div()
                                                                .debug_selector(|| {
                                                                    format!("result-location-{i}")
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .gap_1()
                                                                .text_xs()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .child(tabs::badge(&hit.path, cx))
                                                                .children(category_badges(
                                                                    mask, i, cx,
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .child(detail),
                                                                ),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |s, e: &ClickEvent, _, cx| {
                                                                if e.click_count() == 2
                                                                    && s.reading.hit == i
                                                                {
                                                                    s.confirm_preview(cx)
                                                                } else {
                                                                    s.pick_result(i, cx)
                                                                }
                                                            },
                                                        )),
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .track_scroll(self.reading.search_scroll.clone())
                                .size_full(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .h_full()
                            .child(
                                div()
                                    .px_2()
                                    .h_7()
                                    .flex_shrink_0()
                                    .flex()
                                    .gap_1()
                                    .items_center()
                                    .text_xs()
                                    .when(self.lookup.trail.len() > 1, |d| {
                                        d.children(self.preview_navigation(cx))
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(self.preview_title()),
                                    ),
                            )
                            .when_some(self.preview_picture.as_ref(), |d, pic| {
                                d.child(div().flex_1().min_h_0().child(pic.view()))
                            })
                            .when(
                                self.preview_picture.is_none()
                                    && preview.is_none()
                                    && self.lookup.pending_preview.is_none(),
                                |d| {
                                    d.child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if let Some(error) = &self.lookup.error {
                                                error.clone()
                                            } else if self.busy && !self.project_ready() {
                                                tr("正在读取项目文件…").to_string()
                                            } else if self.lookup.loading {
                                                tr("正在搜索…").to_string()
                                            } else if self.query.read(cx).value().is_empty() {
                                                tr("输入文件名，或用 路径:行号 直接定位")
                                                    .to_string()
                                            } else if self.search_hits.is_empty() {
                                                tr("没有匹配的结果").to_string()
                                            } else {
                                                self.status.clone()
                                            }),
                                    )
                                },
                            )
                            .when(preview.is_some(), |d| {
                                d.child(div().flex_1().min_h_0().child(
                                    if let Some(text) = &self.lookup.markdown {
                                        media::Markdown::new(
                                            text,
                                            &self.settings,
                                            true,
                                            preview.map(|t| live_markdown::embeds::Base {
                                                source: t.source.clone(),
                                                generation: self.reading.preview_generation,
                                                remote: false,
                                            }),
                                            cx,
                                        )
                                        .into_any_element()
                                    } else {
                                        self.reader_view(true, cx)
                                    },
                                ))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .truncate()
                            .child(self.status.clone()),
                    ),
            );
        self.sheet(card.into_any_element(), cx)
    }
}

impl Workspace {
    fn search_key(&self, cx: &App) -> SearchKey {
        SearchKey {
            project: self.root.clone(),
            query: self.query.read(cx).value().to_string(),
            case_sensitive: self.settings.case_sensitive,
            whole_word: self.settings.whole_word,
            scope: self.search_scope.read(cx).value().to_string(),
            regex: self.search_regex,
            indexed: self.index_ready,
            scan_file_mib: self.settings.scan_file_mib,
        }
    }
    pub(super) fn accept_search(
        &mut self,
        result: anyhow::Result<alula_code::Lookup>,
        cx: &mut Context<Self>,
    ) {
        self.release_memory_at = Some(cx.background_executor().now() + Duration::from_secs(60));
        let initial = std::mem::take(&mut self.lookup.loading);
        let found = match result {
            Ok(found) => found,
            Err(e) => {
                if initial {
                    self.status = e.to_string();
                }
                return;
            }
        };
        let report = found.report;
        if !initial {
            // A refresh must not replace a preview, redirect a queued Return,
            // or repopulate a page invalidated by an edit or a new inventory.
            let Some(cache) = &self.recent_search else {
                return;
            };
            if !self.lookup.reused
                || !Arc::ptr_eq(&cache.hits, &self.search_hits)
                || cache.key != self.search_key(cx)
            {
                return;
            }
            let Some(selected) = cache.hits.get(cache.selected) else {
                return;
            };
            let Some(index) = report.hits.iter().position(|hit| hit == selected) else {
                self.recent_search = None;
                return;
            };
            if self.reading.hit != index {
                self.reading.hit = index;
                self.reading
                    .search_scroll
                    .scroll_to_item(index, ScrollStrategy::Center);
            }
        }
        self.lookup.path_hits = found.path_hits;
        self.lookup.symbol_hits = found.symbol_hits;
        self.status = tf!(
            "{} 条结果 · {} 个文件名匹配{}",
            "Results: {} · File name matches: {}{}",
            report.hits.len(),
            found.path_hits,
            if report.result_limit_reached || report.file_limit_reached {
                tr(" · 已截断")
            } else {
                ""
            }
        );
        if self.search_hits.as_ref() != report.hits.as_slice() {
            self.search_hits = report.hits.into();
        }
        let cache = RecentSearch {
            key: self.search_key(cx),
            when: cx.background_executor().now(),
            hits: self.search_hits.clone(),
            paths: self.lookup.path_hits,
            symbols: self.lookup.symbol_hits,
            selected: self.reading.hit,
            summary: self.status.clone(),
        };
        self.lookup.filters = Filters::new(&cache);
        self.recent_search = Some(cache);
        if initial {
            let open = self.lookup.open_when_ready;
            self.pick_result(0, cx);
            self.lookup.open_when_ready = open;
        }
    }
    // Only leaving the overlay starts the retention period. Edits, candidate
    // popovers and preview changes can reset results while the query is in use.
    pub(super) fn dismiss_search(&mut self, cx: &App) {
        if self.overlay == Overlay::Search {
            let now = cx.background_executor().now();
            self.reading.search_closed_at = Some(now);
            self.release_memory_at = Some(now + Duration::from_secs(5));
            self.lookup.cache = None;
            self.clear_search();
            self.overlay = Overlay::None;
        }
    }

    pub(super) fn expire_search_query(
        &mut self,
        now: Instant,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let minutes = self.settings.search_clear_minutes;
        let lifetime = if minutes == 0 {
            RESULT_TTL_WITHOUT_QUERY_EXPIRY
        } else {
            Duration::from_secs(u64::from(minutes) * 60)
        };
        for project in self.parked.values_mut() {
            project.expire_search(now, lifetime, minutes != 0);
        }
        if self.overlay != Overlay::Search
            && let Some(closed) = self.reading.search_closed_at
            && now.saturating_duration_since(closed) >= lifetime
        {
            self.recent_search = None;
            if minutes != 0 {
                self.reading.search_closed_at = None;
                replace_input(&self.query, "", w, cx);
            }
        }
    }

    pub(super) fn clear_search(&mut self) {
        self.reading.invalidate();
        self.reading.preview = None;
        if let Some(pic) = self.preview_picture.take() {
            self.retired_images.push(pic.image);
        }
        self.reading.preview_generation += 1;
        self.search_cancel.store(true, Ordering::Relaxed);
        self.search_generation += 1;
        self.search_hits = Arc::default();
        self.lookup.reset();
        self.reading.hit = 0;
    }
    pub(super) fn schedule_search(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) && self.overlay == Overlay::Search {
            self.recent_search = None;
            self.clear_search();
            let g = self.search_generation;
            // Short prefixes and unfinished regexes often match entire projects.
            let delay = if !self.search_regex && self.query.read(cx).text().chars().nth(4).is_some()
            {
                90
            } else {
                170
            };
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let _ = weak.update(cx, |s, cx| {
                    if s.search_generation == g && s.overlay == Overlay::Search {
                        s.search(cx)
                    }
                });
            })
            .detach();
            cx.notify();
        }
    }
    pub(super) fn search(&mut self, cx: &mut Context<Self>) {
        self.clear_search();
        // The first Open reply resumes the query with a complete file list.
        if self.busy && !self.project_ready() {
            self.lookup.loading = !self.query.read(cx).value().trim().is_empty();
            cx.notify();
            return;
        }
        if self.query.read(cx).value().trim().is_empty() {
            self.status = tr("输入关键词搜索项目").into();
            cx.notify();
            return;
        }
        let index = self.index_path.clone().filter(|_| self.index_ready);
        let Some(root) = self.root.clone() else {
            return;
        };
        let key = self.search_key(cx);
        let pattern = find::Pattern::compile(
            self.query.read(cx).value(),
            key.case_sensitive,
            key.whole_word,
            key.regex,
        );
        let scope = match (pattern, alula_code::FileScope::parse(&key.scope)) {
            (Ok(pattern), Ok(scope)) => {
                self.lookup.highlight = Some((pattern, None));
                scope
            }
            (Err(e), _) | (_, Err(e)) => {
                self.status = e.to_string();
                self.lookup.error = Some(self.status.clone());
                cx.notify();
                return;
            }
        };
        if let Some(cache) = &self.recent_search
            && cache.key == key
            // An empty page has no preview whose revision we can validate.
            && !cache.hits.is_empty()
        {
            let age = cx
                .background_executor()
                .now()
                .saturating_duration_since(cache.when);
            self.lookup.reused = true;
            self.search_hits = cache.hits.clone();
            self.lookup.filters = Filters::new(cache);
            self.lookup.path_hits = cache.paths;
            self.lookup.symbol_hits = cache.symbols;
            self.status = cache.summary.clone();
            self.pick_result(cache.selected, cx);
            cx.notify();
            if age < REFRESH_AFTER {
                return;
            }
        }
        let query = key.query;
        self.search_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.search_cancel.clone();
        self.search_generation += 1;
        let request = self.search_generation;
        let generation = self.repo_generation;
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        let options = SearchOptions {
            max_files: self.files.len(),
            text_index: self.text_index.as_ref().map(|state| state.index.clone()),
            cache: Some(self.lookup.cache.get_or_insert_default().clone()),
            max_file_bytes: alula_code::scan_file_bytes(self.settings.scan_file_mib),
            case_sensitive: self.settings.case_sensitive,
            whole_word: self.settings.whole_word,
            regex: self.search_regex,
            scope,
            git_executable: Some(self.git_path()),
            ..Default::default()
        };
        let paths = self.files.clone();
        if !self.lookup.reused {
            self.lookup.loading = true;
            self.status = tr("正在搜索…").into();
        }
        std::thread::spawn(move || {
            let result = alula_code::project_search(
                &root,
                &paths,
                &query,
                index.as_deref(),
                &options,
                &cancel,
            );
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(Response::Search(generation, request, result));
                let _ = wake.try_send(());
            }
        });
        cx.notify();
    }
}

fn result_style() -> HighlightStyle {
    HighlightStyle {
        background_color: Some(find::tint(false)),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    }
}

/// Keep this exact occurrence visible, including when one line has many hits.
/// The range is in bytes, while the budget is in approximate display columns.
fn centered_title(
    line: &str,
    range: std::ops::Range<usize>,
    columns: usize,
) -> (String, std::ops::Range<usize>) {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    let hit = &line[range.clone()];
    let mut before = line[..range.start].trim_start();
    let mut after = line[range.end..].trim_end();
    let budget = columns.saturating_sub(hit.width() + 4);
    let left = (budget / 2).min(before.width());
    let right = budget.saturating_sub(left);
    let mut width = 0;
    let first = before
        .char_indices()
        .rev()
        .find_map(|(i, c)| {
            width += c.width().unwrap_or(1);
            (width > left).then_some(i + c.len_utf8())
        })
        .unwrap_or_default();
    let mut width = 0;
    let last = after
        .char_indices()
        .find_map(|(i, c)| {
            width += c.width().unwrap_or(1);
            (width > right).then_some(i)
        })
        .unwrap_or(after.len());
    let prefix = if first > 0 { "…" } else { "" };
    let suffix = if last < after.len() { "…" } else { "" };
    before = &before[first..];
    after = &after[..last];
    let start = prefix.len() + before.len();
    (
        format!("{prefix}{before}{hit}{after}{suffix}").replace('\t', " "),
        start..start + hit.len(),
    )
}

#[cfg(test)]
mod tests {
    use super::{Category, centered_title};
    #[test]
    fn workbench_category_colors_stay_distinct_in_both_appearances() {
        for dark in [false, true] {
            let colors = Category::ALL.map(|c| c.color(dark));
            for (i, c) in colors.iter().enumerate() {
                assert!(!colors[..i].contains(c));
                assert_eq!(c.l > 0.5, dark);
            }
        }
    }

    #[test]
    fn long_result_centers_the_intended_occurrence_even_after_wide_characters() {
        let line = format!(
            "...needle {}needle {}",
            "中文\t".repeat(100),
            "x".repeat(100)
        );
        let start = line.rfind("needle").unwrap();
        let (title, span) = centered_title(&line, start..start + 6, 34);
        assert!(title.starts_with('…') && title.ends_with('…'));
        assert_eq!(&title[span], "needle");
        assert!(unicode_width::UnicodeWidthStr::width(title.as_str()) <= 34);
    }
}
