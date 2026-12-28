//! Fixed-width annotation lanes. The editor always contains the original source.
use super::*;
use alula_core::BlameLine;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::RopeExt;
use std::sync::OnceLock;

// Only line numbers vary within one (commit, original path) pair, even
// across renames. Share the metadata and presentation across all such rows.
pub(super) struct BlameRows {
    positions: Box<[(usize, usize)]>,
    commits: Box<[BlameLine]>,
}
impl From<Vec<BlameLine>> for BlameRows {
    fn from(lines: Vec<BlameLine>) -> Self {
        let mut ids = std::collections::HashMap::new();
        let mut commits = Vec::new();
        let positions = lines
            .into_iter()
            .map(|line| {
                let original = line.original_line;
                let index = *ids
                    .entry((line.id.clone(), line.original_path.clone()))
                    .or_insert_with(|| {
                        commits.push(line);
                        commits.len() - 1
                    });
                (index, original)
            })
            .collect();
        Self {
            positions,
            commits: commits.into_boxed_slice(),
        }
    }
}
impl BlameRows {
    pub fn get(&self, index: usize) -> Option<&BlameLine> {
        Some(&self.commits[self.positions.get(index)?.0])
    }
    pub fn line(&self, index: usize) -> Option<BlameLine> {
        let (commit, original_line) = *self.positions.get(index)?;
        Some(BlameLine {
            line: index + 1,
            original_line,
            ..self.commits[commit].clone()
        })
    }
}

pub(super) struct AttributionRows {
    pub(super) rows: BlameRows,
    personal: OnceLock<Box<[bool]>>,
    width: usize,
    dates: Vec<SharedString>,
}
impl AttributionRows {
    pub fn new(rows: Vec<BlameLine>) -> Self {
        let rows = BlameRows::from(rows);
        let width = rows
            .commits
            .iter()
            .map(|l| author(l).chars().map(units).sum())
            .max()
            .unwrap_or(0);
        let dates = rows
            .commits
            .iter()
            .map(|r| local_date(r, "%m-%d").into())
            .collect();
        Self {
            dates,
            rows,
            personal: OnceLock::new(),
            width,
        }
    }

    pub(super) fn is_personal(&self, i: usize) -> bool {
        self.personal
            .get()
            .is_some_and(|mine| mine[self.rows.positions[i].0])
    }
}

impl Workspace {
    // Resolve optional highlights only after publishing the authors. Store the
    // result on these exact rows so an older worker cannot tint a newer file.
    pub(super) fn load_personal_blame(&self, cx: &mut Context<Self>) {
        if !self.settings.highlight_branch_author
            || !self.tools.blame_enabled
            || !self.has_source_view()
        {
            return;
        }
        let (Some(root), Some(records)) = (&self.root, &self.annotations) else {
            return;
        };
        if records.personal.get().is_some() {
            return;
        }
        let reader = self.review_reader(root);
        let token = self.tools.blame_cancel.clone();
        let records = records.clone();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .spawn(async move {
                    records.personal.get_or_init(|| {
                        let mine = reader(token)
                            .and_then(|r| r.personal_branch_commits())
                            .unwrap_or_default();
                        records
                            .rows
                            .commits
                            .iter()
                            .map(|r| mine.contains(&r.id))
                            .collect()
                    });
                })
                .await;
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}
pub(super) fn author_width(font: f32) -> f32 {
    (font * 8.).clamp(88., 144.)
}

pub(super) fn author(l: &BlameLine) -> &str {
    if l.uncommitted {
        tr("未提交")
    } else {
        &l.author
    }
}
pub(super) fn blame_tint(line: &BlameLine, now: i64, dark: bool) -> Option<Hsla> {
    if line.uncommitted {
        return None;
    }
    let authored = chrono::DateTime::from_timestamp(line.date.parse().ok()?, 0)?;
    let age = now.saturating_sub(authored.timestamp());
    let teal = Hsla::from(rgb(if dark { 0x6ac4dc } else { 0x299bb4 }));
    Some(if age <= 7 * 86_400 {
        teal.opacity(0.24)
    } else if age <= 30 * 86_400 {
        teal.opacity(0.12)
    } else {
        Hsla::from(rgb(if dark { 0xffffff } else { 0x000000 })).opacity(0.06)
    })
}
fn units(c: char) -> usize {
    if c.is_ascii() { 1 } else { 2 }
}
fn fit(s: &str, capacity: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        used += units(c);
        if used > capacity {
            out.pop();
            out.push('…');
            break;
        }
        out.push(c)
    }
    out
}
fn local_date(line: &BlameLine, format: &str) -> String {
    if line.uncommitted {
        return String::new();
    }
    line.date
        .parse()
        .ok()
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map(|t| t.with_timezone(&chrono::Local).format(format).to_string())
        .unwrap_or_default()
}
fn commit_hint(line: &BlameLine) -> String {
    if line.uncommitted {
        return tr("尚未提交").into();
    }
    let date = local_date(line, "%Y-%m-%d %H:%M");
    format!("{}  ·  {date}\n{}\n{}", line.author, line.id, line.summary)
}

pub(super) fn commit_tip(
    line: Option<&BlameLine>,
    id: String,
    w: &mut Window,
    cx: &mut App,
) -> AnyView {
    let text = line
        .map(commit_hint)
        .unwrap_or_else(|| tr("该行暂无提交信息").into());
    gpui_component::tooltip::Tooltip::element(move |_, _| {
        div()
            .debug_selector(|| id.clone())
            .max_w(px(410.))
            .py_1()
            .child(text.clone())
    })
    .build(w, cx)
}

const MARK: f32 = 18.;
const STRIPE: f32 = 6.;
const GO_LINK: f32 = 14.;
const FOLD: f32 = 14.;

#[cfg(test)]
thread_local! {
    pub(super) static PAINTED_BOOKMARK: std::cell::Cell<Option<(usize, Bounds<Pixels>)>> = const { std::cell::Cell::new(None) };
}

enum Marker {
    Change { bookmarked: bool },
    Author(Arc<AttributionRows>),
    Go(String),
    Fold { closed: bool, end: usize },
}

impl Workspace {
    pub(super) fn go_gutter(&self) -> bool {
        self.page == Page::Code
            && !self.tools.modified
            && self
                .selected
                .as_ref()
                .is_some_and(|p| alula_code::LanguageId::detect(p) == alula_code::LanguageId::Go)
    }
    pub(super) fn refresh_go_markers(&mut self) {
        if !self.content_loaded || !self.go_gutter() {
            return;
        }
        let Some(source) = self
            .selected
            .as_ref()
            .and_then(|p| self.reading.sources.get(p))
            .cloned()
        else {
            return;
        };
        self.drawers.go_token.store(true, Ordering::Relaxed);
        self.drawers.go_token = Arc::default();
        let stop = self.drawers.go_token.clone();
        let key = self.session.key();
        let files = self.files.clone();
        let text = self.content.clone();
        let db = self.index_path.clone().filter(|_| self.index_ready);
        let overrides = self.go_overrides();
        let scan_mib = self.settings.scan_file_mib;
        let tx = self.sender.clone();
        std::thread::spawn(move || {
            let index = db.and_then(|p| navigation::open_index(&p, source.project_root()).ok());
            let markers = navigation::go_markers(
                index.as_ref(),
                &source,
                &text,
                &files,
                overrides,
                scan_mib,
                &stop,
            )
            .unwrap_or_default();
            if !stop.load(Ordering::Relaxed) {
                let _ = tx.send(Response::GoMarkers(key, stop, markers));
            }
        });
    }

    fn gutter_position(&self, w: &Window, cx: &App) -> Option<navigation::Position> {
        let pos = self.pointer_line(w, cx);
        let y = f32::from(w.mouse_position().y - self.reading.bounds[0].get().origin.y);
        let dy = y - self.viewport.row_y(false, pos.row);
        (dy >= 0. && dy < self.viewport.row_height()).then_some(pos)
    }

    pub(super) fn scroll_gutter(
        &mut self,
        preview: bool,
        event: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) {
        let input = if preview { &self.preview } else { &self.reader };
        let dy = event.delta.pixel_delta(input.read(cx).code_viewport().1).y;
        if dy == px(0.) {
            return;
        }
        input.update(cx, |r, cx| {
            let mut target = r.code_scroll();
            target.y -= dy;
            r.sync_code_scroll(target, cx);
        });
        self.resume_reader_preload(cx);
        self.close_source_change(cx);
        self.reading.notice = None;
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn gutter(
        &self,
        input: AnyElement,
        preview: bool,
        numbered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let source = !preview && self.page == Page::Code;
        let project = source && self.selected.as_ref().is_some_and(|p| !p.is_absolute());
        let marks = project && !self.tools.modified;
        let changes = project && !self.source_changes.diff.blocks.is_empty();
        let records = if preview {
            None
        } else {
            self.annotations.clone()
        };
        let go = source && self.go_gutter() && !self.drawers.go_markers.is_empty();
        let folding = source
            && !self.tools.editing
            && !self.tools.modified
            && !self.folding.blocks.is_empty();
        if !numbered && !project && !go && !folding && records.is_none() {
            return if source {
                self.sticky_reader(input, 0., 0.0..0.0, cx)
            } else {
                input
            };
        }
        let code_size = self.settings.font_size;
        let mono = font(cx.theme().mono_font_family.clone());
        let ts = cx.text_system();
        let digit = ts
            .advance(ts.resolve_font(&mono), px(code_size), '0')
            .map_or(code_size * 0.61, |v| f32::from(v.width));
        let names = records
            .as_ref()
            .map_or(0., |a| (a.width as f32 * digit + 12.).clamp(36., 158.));
        let authors = if names == 0. {
            0.
        } else {
            names + digit * 5. + 5.
        };
        let margin = if project { MARK } else { 0. };
        let inset = margin + if go { GO_LINK } else { 0. };
        let controls = inset + authors + if records.is_some() { 4. } else { 0. };
        // Keep 6px before the arrow and 3px between the arrow and the code.
        let gap = if folding || (source && numbered) {
            FOLD + 9.
        } else if numbered {
            8.
        } else {
            0.
        };
        let reader = if preview { &self.preview } else { &self.reader };
        let line_count = reader.read(cx).text().lines_len();
        let digits = line_count.max(1).ilog10() + 1;
        let numbers = if numbered { digits as f32 * digit } else { 0. };
        let width = controls + numbers + gap;
        let personal = self.settings.highlight_branch_author;
        let accent = cx.theme().primary;
        let foreground = cx.theme().foreground;
        let secondary = foreground.opacity(0.62);
        let weak = cx.weak_entity();
        let marker_view = weak.clone();
        let tips = records.clone();
        let reader = reader.clone();
        let lane = canvas(
            // Lay out only visible hit boxes, after the reader has measured
            // its wrapped rows. Scrolling and bookmarks stay on the same lane.
            move |rect, w, cx| {
                if !changes && !go && !folding && tips.is_none() {
                    return vec![];
                }
                let fold_x = folding.then_some(width - FOLD - 3.);
                let Ok(links) = marker_view.read_with(cx, |s, cx| {
                    let input = s.reader.read(cx);
                    let folded = input.code_folds();
                    // The reader layer updates during paint. Hit boxes are prepainted
                    // earlier, so use this frame's scroll and visual row starts here.
                    let (scroll, height, _) = input.code_viewport();
                    let h = f32::from(height).max(1.);
                    let starts = input.code_row_starts();
                    let top = (f32::from(scroll) / h).floor() as usize;
                    let first = if starts.is_empty() {
                        top
                    } else {
                        starts.partition_point(|&v| v <= top).saturating_sub(1)
                    };
                    let mut links = Vec::new();
                    for i in first..line_count {
                        let row = starts.get(i).copied().unwrap_or(i);
                        let y = viewport::READER_INSET + row as f32 * h - f32::from(scroll);
                        if y >= f32::from(rect.size.height) {
                            break;
                        }
                        if starts.get(i + 1) == Some(&row) {
                            continue;
                        }
                        if changes && s.source_changes.diff.block_at(i).is_some() {
                            let end = starts.get(i + 1).copied().unwrap_or(row + 1);
                            links.push((
                                i,
                                0.,
                                y,
                                (end - row) as f32 * h,
                                Marker::Change {
                                    bookmarked: marks && s.bookmark_at(i).is_some(),
                                },
                            ));
                        }
                        if let Some(rows) = &tips
                            && rows.rows.get(i).is_some()
                        {
                            links.push((i, inset, y, h, Marker::Author(rows.clone())));
                        }
                        if go && let Some(mark) = s.drawers.go_markers.get(&i) {
                            links.push((i, margin, y, h, Marker::Go(mark.hint.clone())));
                        }
                        if let (Some(x), Some(&end)) = (fold_x, s.folding.blocks.get(&i)) {
                            let closed = folded.iter().any(|r| r.start == i + 1);
                            links.push((i, x, y, h, Marker::Fold { closed, end }));
                        }
                    }
                    links
                }) else {
                    return vec![];
                };
                links
                    .into_iter()
                    .map(|(i, x, y, h, marker)| {
                        let (id, lane_width, folded) = match &marker {
                            Marker::Change { bookmarked } => (
                                "change-row",
                                if *bookmarked { MARK - 9. } else { MARK },
                                None,
                            ),
                            Marker::Author(_) => ("blame-row", authors, None),
                            Marker::Fold { closed, .. } => ("fold-row", FOLD, Some(*closed)),
                            Marker::Go(_) => ("go-contract", GO_LINK, None),
                        };
                        let mut element = div()
                            .id((id, i))
                            .debug_selector(move || format!("{id}-{i}"))
                            .when(matches!(marker, Marker::Change { .. }), |d| {
                                let view = marker_view.clone();
                                let menu = view.clone();
                                d.block_mouse_except_scroll()
                                    .hover(|d| d.bg(accent.opacity(0.2)))
                                    .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                                        let _ = menu.update(cx, |s, cx| {
                                            s.show_source_menu(
                                                navigation::Position { row: i, byte: 0 },
                                                w,
                                                cx,
                                            );
                                        });
                                    })
                                    .on_click(move |_, _, cx| {
                                        let _ =
                                            view.update(cx, |s, cx| s.show_source_change(i, cx));
                                        cx.stop_propagation();
                                    })
                            })
                            .when_some(folded, |d, closed| {
                                let view = marker_view.clone();
                                let menu = view.clone();
                                d.block_mouse_except_scroll()
                                    .on_click(move |_, w, cx| {
                                        let _ = view.update(cx, |s, cx| s.toggle_fold(i, w, cx));
                                    })
                                    .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                                        let _ = menu.update(cx, |s, cx| {
                                            if let Some(at) = s.gutter_position(w, cx) {
                                                s.show_source_menu(at, w, cx)
                                            }
                                        });
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_sm()
                                    .text_color(if closed { accent } else { secondary })
                                    .hover(|d| d.bg(accent.opacity(0.1)).text_color(accent))
                                    .child(
                                        gpui_component::Icon::new(if closed {
                                            IconName::ChevronRight
                                        } else {
                                            IconName::ChevronDown
                                        })
                                        .xsmall(),
                                    )
                            })
                            .w(px(lane_width))
                            .h(px(h))
                            .cursor_pointer()
                            .tooltip(move |w, cx| {
                                let hint = match &marker {
                                    Marker::Change { .. } => tr("查看此处改动").to_owned(),
                                    Marker::Author(rows) => {
                                        return commit_tip(
                                            rows.rows.get(i),
                                            format!("blame-tip-{i}"),
                                            w,
                                            cx,
                                        );
                                    }
                                    Marker::Go(hint) => hint.clone(),
                                    Marker::Fold { closed, end } => {
                                        let action =
                                            if *closed { tr("展开") } else { tr("折叠") };
                                        tf!(
                                            "{action}第 {}–{} 行",
                                            "{action} lines {}–{}",
                                            i + 2,
                                            end
                                        )
                                    }
                                };
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                            })
                            .into_any_element();
                        element.prepaint_as_root(
                            rect.origin + point(px(x), px(y)),
                            gpui::size(px(lane_width).into(), px(h).into()),
                            w,
                            cx,
                        );
                        element
                    })
                    .collect::<Vec<_>>()
            },
            move |rect, mut links, w, cx| {
                for link in &mut links {
                    link.paint(w, cx);
                }
                let editor = reader.read(cx);
                let h = f32::from(editor.code_viewport().1);
                let current = editor.cursor_position().line as usize;
                let Ok(rows) = weak.read_with(cx, |s, _| {
                    let y = |i| s.viewport.row_y(preview, i);
                    s.viewport
                        .rows(preview, rect.size.height.into())
                        .filter(|&i| i < line_count && y(i + 1) > y(i))
                        .map(|i| {
                            (
                                i,
                                y(i),
                                marks && s.bookmark_at(i).is_some(),
                                if go { s.drawers.go_jump(i) } else { None },
                                s.source_changes
                                    .diff
                                    .markers
                                    .get(i)
                                    .copied()
                                    .filter(|_| changes),
                                (y(i + 1) - y(i)).max(h),
                            )
                        })
                        .collect::<Vec<_>>()
                }) else {
                    return;
                };
                if h < 1. {
                    return;
                }
                let ts = w.text_system();
                let font = ts.resolve_font(&mono);
                let baseline = ts.baseline_offset(font, px(code_size), px(h));
                // The digit ink sits above the baseline, not at the center of the line box.
                let cap = ts.cap_height(font, px(code_size));
                let digit_center = if cap > px(0.) {
                    f32::from(baseline - cap / 2.)
                } else {
                    h / 2.
                };
                let bookmark_top = (digit_center - 5.5).clamp(0., (h - 11.).max(0.));
                let now = chrono::Utc::now().timestamp();
                let dark = cx.theme().is_dark();
                for (i, y, marked, jump, change, height) in rows {
                    let at = rect.origin + point(px(0.), px(y));
                    if numbered
                        && i == current
                        && let Some(color) = cx.theme().highlight_theme.style.editor_active_line
                    {
                        w.paint_quad(fill(
                            Bounds::new(
                                at + point(px(controls), px(0.)),
                                point_size(numbers + gap, height),
                            ),
                            color,
                        ));
                    }
                    if let Some(tint) = change.and_then(source_changes::marker_color) {
                        let size = if change == Some(alula_code::DiffKind::Removed) {
                            point_size(10., 5.)
                        } else {
                            point_size(STRIPE, height)
                        };
                        w.paint_quad(fill(Bounds::new(at, size), tint));
                    }
                    if let Some(tint) = records
                        .as_ref()
                        .and_then(|r| r.rows.get(i))
                        .and_then(|row| blame_tint(row, now, dark))
                    {
                        let cell =
                            Bounds::new(at + point(px(inset), px(0.)), point_size(authors, h));
                        w.paint_quad(fill(cell, tint));
                    }
                    // Paint author, date and number together with the editor's baseline.
                    let mut label =
                        |x: f32, text: SharedString, color: Hsla, font_size: f32, right: bool| {
                            if text.is_empty() {
                                return;
                            }
                            let run = TextRun {
                                len: text.len(),
                                font: mono.clone(),
                                color,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let line =
                                w.text_system()
                                    .shape_line(text, px(font_size), &[run], None);
                            let dy = baseline - (px(h) + line.ascent - line.descent) / 2.;
                            let dx = if right { px(x) - line.width } else { px(x) };
                            let _ = line.paint(at + point(dx, dy), px(h), w, cx);
                        };
                    if let Some((_, glyph)) = jump {
                        label(margin + 1., glyph.into(), accent, code_size.min(15.), false);
                    }
                    if numbered {
                        label(
                            width - gap,
                            (i + 1).to_string().into(),
                            if i == current { foreground } else { secondary },
                            code_size,
                            true,
                        );
                    }
                    if let Some(records) = &records
                        && let Some(row) = records.rows.get(i)
                    {
                        label(
                            inset + 3.,
                            fit(author(row), ((names - 8.) / digit) as usize).into(),
                            if row.uncommitted {
                                rgb(0xd58015).into()
                            } else {
                                secondary
                            },
                            code_size,
                            false,
                        );
                        label(
                            inset + names,
                            records.dates[records.rows.positions[i].0].clone(),
                            secondary,
                            code_size,
                            false,
                        );
                        if personal && records.is_personal(i) {
                            w.paint_quad(fill(Bounds::new(at, point_size(2., h)), accent));
                        }
                    }
                    if marked {
                        let origin = at + point(px(MARK - 9.), px(bookmark_top));
                        #[cfg(test)]
                        PAINTED_BOOKMARK.set(Some((i, Bounds::new(origin, point_size(7., 11.)))));
                        let mut path = gpui::PathBuilder::fill();
                        path.move_to(origin);
                        for (x, y) in [(7., 0.), (7., 11.), (3.5, 8.), (0., 11.), (0., 0.)] {
                            path.line_to(origin + point(px(x), px(y)));
                        }
                        if let Ok(path) = path.build() {
                            w.paint_path(path, accent)
                        }
                    }
                }
            },
        )
        .size_full();
        let body = div()
            .size_full()
            .relative()
            .overflow_hidden()
            .pl(px(width))
            .child(input)
            .child(
                div()
                    .id(if preview {
                        "preview-gutter"
                    } else {
                        "source-gutter"
                    })
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(width))
                    .h_full()
                    .flex()
                    .overflow_hidden()
                    .on_scroll_wheel(
                        cx.listener(move |s, e, _, cx| s.scroll_gutter(preview, e, cx)),
                    )
                    .when(controls > 0., |d| {
                        d.child(
                            div()
                                .debug_selector(|| "source-gutter".into())
                                .w(px(controls))
                                .h_full(),
                        )
                    })
                    .when(numbered, |d| {
                        d.child(
                            div()
                                .debug_selector(move || {
                                    if preview {
                                        "preview-numbers".into()
                                    } else {
                                        "source-numbers".into()
                                    }
                                })
                                .w(px(numbers))
                                .h_full(),
                        )
                    })
                    .when(!preview && (marks || go || authors > 0.), |d| {
                        d.cursor_pointer()
                    })
                    .when(!preview, |d| {
                        d.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|s, _, w, cx| {
                                if let Some(at) = s.gutter_position(w, cx) {
                                    s.show_source_menu(at, w, cx)
                                }
                            }),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let Some(at) = s.gutter_position(w, cx) else {
                                return;
                            };
                            let x =
                                f32::from(w.mouse_position().x - s.reading.bounds[0].get().left())
                                    + width;
                            if x >= inset && x < controls {
                                if s.page == Page::Code
                                    && let Some(line) = s
                                        .annotations
                                        .as_ref()
                                        .and_then(|a| a.rows.line(at.row))
                                        .filter(|l| !l.uncommitted)
                                {
                                    s.review_attribution(line, w, cx)
                                }
                            } else if go && x >= margin && x < inset {
                                if let Some(mark) = s.drawers.go_markers.get(&at.row) {
                                    let intent = if mark.interface {
                                        navigation::Intent::Implementations
                                    } else {
                                        navigation::Intent::Interfaces
                                    };
                                    s.navigate_at(mark.position, intent, w, cx);
                                }
                            } else if marks && x < controls + numbers {
                                s.mark_position(at, cx)
                            }
                        }))
                    }),
            )
            .child(lane.absolute().inset_0())
            .into_any_element();
        if source {
            self.sticky_reader(body, width, controls..(width - gap), cx)
        } else {
            body
        }
    }
}
fn point_size(x: f32, y: f32) -> Size<Pixels> {
    gpui::size(px(x), px(y))
}

#[cfg(test)]
mod tests {
    use super::fit;
    #[test]
    fn tooltip_distinguishes_commit_from_local_edit() {
        let mut line = alula_core::BlameLine {
            author: "王".into(),
            date: "1735725600".into(),
            id: "abcd1234ef".into(),
            summary: "修复测试".into(),
            ..Default::default()
        };
        let hint = super::commit_hint(&line);
        for part in ["王", "2025-01", "abcd1234ef", "修复测试"] {
            assert!(hint.contains(part));
        }
        line.uncommitted = true;
        assert_eq!(super::commit_hint(&line), "尚未提交");
    }

    #[test]
    fn blame_tints_use_author_age_and_skip_uncommitted_lines() {
        use super::{BlameLine, blame_tint};
        let now = 1_800_000_000i64;
        let tint = |age: i64| {
            let line = BlameLine {
                date: (now - age).to_string(),
                ..Default::default()
            };
            blame_tint(&line, now, false).unwrap()
        };
        let week = tint(7 * 86_400);
        let month = tint(30 * 86_400);
        let old = tint(30 * 86_400 + 1);
        assert_eq!(week.a, 0.24);
        assert_eq!(month.a, 0.12);
        assert_eq!(old.a, 0.06);
        assert_eq!(tint(7 * 86_400 + 1), month);
        let row = BlameLine {
            uncommitted: true,
            date: now.to_string(),
            ..Default::default()
        };
        assert_eq!(blame_tint(&row, now, true), None);
        assert_eq!(blame_tint(&BlameLine::default(), now, true), None);
    }

    #[test]
    fn compact_blame_keeps_original_coordinates() {
        use super::{BlameLine, BlameRows};
        let lines = (1..=20000)
            .map(|i| BlameLine {
                id: format!("{:040x}", i % 100),
                author: "Example".to_owned(),
                date: "1760000000".to_owned(),
                summary: "Update tests".to_owned(),
                original_path: Some(if i <= 10000 { "old.rs" } else { "new.rs" }.into()),
                original_line: i + 7,
                line: i,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let before = std::mem::size_of_val(lines.as_slice());
        let rows = BlameRows::from(lines);
        let after = std::mem::size_of_val(&*rows.positions) + std::mem::size_of_val(&*rows.commits);
        eprintln!("20k blame rows, inline storage only: {before} -> {after} bytes");
        assert!(after < before / 6);
        assert_eq!(rows.commits.len(), 200);
        let line = rows.line(19800).unwrap();
        assert_eq!(line.line, 19801);
        assert_eq!(line.original_line, 19808);
        assert_eq!(line.original_path.unwrap(), std::path::Path::new("new.rs"));
    }
    #[test]
    fn names_truncate_on_character_boundaries() {
        assert_eq!(fit("林晓明", 4), "林…");
        assert_eq!(fit("Lin", 4), "Lin");
    }
}
