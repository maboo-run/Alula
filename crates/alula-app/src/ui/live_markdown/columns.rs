//! Column widths and horizontal movement belong to one table, not the document.
//! The same geometry drives shaping, cell hit testing and the resize handles.
use super::*;
use markdown::mdast::AlignKind;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::RwLock};

const MIN: f32 = 72.;
const MAX: f32 = 2400.;

pub(super) struct Column {
    pub align: AlignKind,
    pub share: f32,
}

pub(super) struct Columns {
    pub auto: Vec<Column>,
    overrides: BTreeMap<(usize, usize), (AlignKind, usize)>,
    view: RwLock<View>,
}

#[derive(Default)]
struct View {
    key: String,
    widths: Vec<u16>,
    scroll: Pixels,
    active: bool,
}

impl Columns {
    pub fn new(auto: Vec<Column>, overrides: BTreeMap<(usize, usize), (AlignKind, usize)>) -> Self {
        Self {
            auto,
            overrides,
            view: Default::default(),
        }
    }
    pub fn alignment(&self, row: usize, col: usize) -> AlignKind {
        self.overrides
            .get(&(row, col))
            .map_or_else(|| self.auto[col].align, |v| v.0)
    }

    pub fn prefix_len(&self, row: usize, col: usize) -> usize {
        self.overrides.get(&(row, col)).map_or(0, |v| v.1)
    }

    pub fn bind(&self, key: String, s: &Workspace) {
        let mut view = self.view.write().unwrap();
        let drag = s.tools.tables.drag.as_ref().filter(|d| d.hit.key == key);
        let saved = s
            .settings
            .markdown_columns
            .get(&key)
            .filter(|v| v.len() == self.auto.len());
        let widths = drag
            .filter(|d| matches!(d.kind, Action::Resize(_)))
            .map(|d| &d.widths)
            .or(saved);
        match widths {
            Some(v) => view.widths.clone_from(v),
            None => view.widths.clear(),
        }
        view.scroll = s
            .tools
            .tables
            .offsets
            .get(&key)
            .copied()
            .unwrap_or_default();
        view.active = drag.is_some() || s.tools.tables.activity.contains_key(&key);
        view.key = key;
    }
    pub fn layout(&self, width: Pixels) -> Layout {
        let view = self.view.read().unwrap();
        let mut edges = vec![px(0.)];
        let mut total = px(0.);
        // Budget the minimum for every column before dividing the remainder.
        // Only explicit widths or too many columns should cause overflow.
        let spare = (width - px(MIN) * self.auto.len() as f32).max(px(0.));
        for (i, col) in self.auto.iter().enumerate() {
            let size = view.widths.get(i).map_or_else(
                || px(MIN) + spare * col.share,
                |n| px((*n as f32).clamp(MIN, MAX)),
            );
            total += size;
            edges.push(total);
        }
        let shift = view.scroll.clamp(px(0.), (total - width).max(px(0.)));
        Layout {
            edges,
            shift,
            total,
        }
    }
}

pub(super) struct Layout {
    pub edges: Vec<Pixels>,
    pub shift: Pixels,
    pub total: Pixels,
}
impl Layout {
    pub fn x(&self, i: usize) -> Pixels {
        self.edges[i] - self.shift
    }
    pub fn width(&self, i: usize) -> Pixels {
        self.edges[i + 1] - self.edges[i]
    }
}

#[derive(Clone)]
struct Hit {
    key: String,
    area: Bounds<Pixels>,
    edges: Vec<Pixels>,
    shift: Pixels,
    total: Pixels,
    thumb: Option<Bounds<Pixels>>,
}
#[derive(Clone, Copy)]
enum Action {
    Resize(usize),
    Pan,
}
impl Hit {
    fn action(&self, at: Point<Pixels>) -> Option<Action> {
        if self.thumb.is_some_and(|t| t.contains(&at)) {
            return Some(Action::Pan);
        }
        self.edges
            .iter()
            .skip(1)
            .position(|x| (*x - at.x).abs() <= px(4.))
            .map(Action::Resize)
    }
    fn max(&self) -> Pixels {
        (self.total - self.area.size.width).max(px(0.))
    }
}

#[derive(Clone, Default)]
pub(super) struct Targets(Rc<RefCell<Vec<Hit>>>, Rc<std::cell::Cell<bool>>);
impl Targets {
    pub fn hover_changed(&self, pos: Point<Pixels>) -> bool {
        let active = self.hit(pos).is_some_and(|hit| hit.action(pos).is_some());
        active || self.1.get()
    }
    fn hit(&self, at: Point<Pixels>) -> Option<Hit> {
        self.0
            .borrow()
            .iter()
            .find(|h| h.area.contains(&at))
            .cloned()
    }
    pub fn record(
        &self,
        columns: &Columns,
        b: Bounds<Pixels>,
        layout: &Layout,
        last: bool,
        w: &mut Window,
        accent: Hsla,
    ) {
        let edges: Vec<_> = layout
            .edges
            .iter()
            .map(|v| b.left() + *v - layout.shift)
            .collect();
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| f.tables.push((b, edges.clone())));
        let view = columns.view.read().unwrap();
        let thumb = if last && layout.total > b.size.width + px(0.5) {
            let width = b.size.width;
            let len = (width * (width / layout.total)).max(px(30.)).min(width);
            let x = b.left() + (width - len) * (layout.shift / (layout.total - width));
            let top = b.bottom() - px(7.);
            #[cfg(test)]
            FRAME.with_borrow_mut(|f| {
                f.overflow.push((
                    layout.shift > px(0.5),
                    layout.total - width - layout.shift > px(0.5),
                    view.active,
                ))
            });
            if view.active {
                w.paint_quad(fill(
                    Bounds::new(point(b.left(), top), size(width, px(6.))),
                    accent.opacity(0.10),
                ));
                w.paint_quad(
                    fill(
                        Bounds::new(point(x, top), size(len, px(6.))),
                        accent.opacity(0.65),
                    )
                    .corner_radii(px(3.)),
                );
            }
            Some(Bounds::new(point(x, top - px(2.)), size(len, px(9.))))
        } else {
            None
        };
        self.0.borrow_mut().push(Hit {
            key: view.key.clone(),
            area: b,
            edges,
            shift: layout.shift,
            total: layout.total,
            thumb,
        });
    }
    // Use the freshly painted input caret and column edges so the ring follows
    // alignment, multiline cells, resized columns and independent table scroll.
    pub fn focus_cell(
        &self,
        col: usize,
        input: &InputState,
        w: &mut Window,
        cx: &App,
    ) -> Option<(String, Pixels)> {
        if !input.focus_handle(cx).is_focused(w) {
            return None;
        }
        let caret = input.caret_bounds()?;
        let hits = self.0.borrow();
        let row = hits
            .iter()
            .find(|r| r.area.top() <= caret.center().y && caret.center().y < r.area.bottom())?;
        let left = *row.edges.get(col)?;
        let right = *row.edges.get(col + 1)?;
        let rect = Bounds::new(
            point(left, row.area.top()),
            size(right - left, row.area.size.height),
        );
        let color = cx.theme().primary;
        w.paint_quad(quad(
            rect,
            px(2.),
            transparent_black(),
            px(1.5),
            color,
            BorderStyle::Solid,
        ));
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| f.focused_cell = Some(rect));
        // Keep the insertion point visible through the input's blink cycle.
        if input.code_selection().is_empty()
            && !input.has_marked_text()
            && rect.contains(&caret.center())
        {
            w.paint_quad(fill(caret, color));
            #[cfg(test)]
            FRAME.with_borrow_mut(|f| f.table_caret = Some(caret));
        }
        let target = if rect.size.width <= row.area.size.width {
            rect
        } else {
            caret
        };
        let dx = (target.left() - row.area.left()).min(px(0.))
            + (target.right() - row.area.right()).max(px(0.));
        (dx.abs() > px(0.5)).then(|| (row.key.clone(), (row.shift + dx).clamp(px(0.), row.max())))
    }

    pub fn feedback(&self, hitbox: &Hitbox, w: &mut Window, cx: &App) {
        // Overlay the clipped content, including images. Keep only edges
        // which still have content beyond the viewport.
        let shadow = gpui::black();
        for row in self.0.borrow().iter().filter(|r| r.max() > px(0.5)) {
            let b = row.area;
            let width = px(12.).min(b.size.width * 0.5);
            for (amount, x, angle) in [
                (row.shift, b.left(), 90.),
                (row.max() - row.shift, b.right() - width, 270.),
            ] {
                if amount > px(0.5) {
                    let opacity = if cx.theme().is_dark() { 0.32 } else { 0.13 };
                    w.paint_quad(fill(
                        Bounds::new(point(x, b.top()), size(width, b.size.height)),
                        linear_gradient(
                            angle,
                            linear_color_stop(shadow.opacity(opacity), 0.),
                            linear_color_stop(shadow.opacity(0.), 1.),
                        ),
                    ));
                }
            }
        }
        let pos = w.mouse_position();
        if let Some(hit) = self.hit(pos)
            && let Some(kind) = hit.action(pos)
        {
            self.1.set(true);
            w.set_cursor_style(
                match kind {
                    Action::Pan => CursorStyle::OpenHand,
                    _ => CursorStyle::ResizeColumn,
                },
                hitbox,
            );
            if let Action::Resize(i) = kind {
                for row in self.0.borrow().iter().filter(|r| r.key == hit.key) {
                    w.paint_quad(fill(
                        Bounds::new(
                            point(row.edges[i + 1] - px(1.), row.area.top()),
                            size(px(2.), row.area.size.height),
                        ),
                        cx.theme().primary,
                    ));
                }
            }
        }
    }
}

#[derive(Default)]
pub(in crate::ui) struct Tables {
    offsets: BTreeMap<String, Pixels>,
    activity: BTreeMap<String, Task<()>>,
    drag: Option<Drag>,
}
struct Drag {
    hit: Hit,
    kind: Action,
    start: Pixels,
    widths: Vec<u16>,
}

impl Workspace {
    pub(super) fn reveal_column(&mut self, key: String, offset: Pixels, cx: &mut Context<Self>) {
        self.tools.tables.offsets.insert(key.clone(), offset);
        self.show_scrollbar(key, cx);
    }

    // Replacing a task cancels the previous timeout for just this table.
    fn show_scrollbar(&mut self, key: String, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(Duration::from_millis(850));
        self.tools.tables.activity.insert(
            key.clone(),
            cx.spawn(async move |weak, cx| {
                timer.await;
                let _ = weak.update(cx, |s, cx| {
                    s.tools.tables.activity.remove(&key);
                    cx.notify();
                });
            }),
        );
        cx.notify();
    }

    pub(super) fn column_hover(&mut self, t: &Targets, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if self.tools.tables.drag.is_none()
            && let Some(hit) = t.hit(pos)
            && hit.thumb.is_some()
            && pos.y >= hit.area.bottom() - px(10.)
        {
            self.show_scrollbar(hit.key, cx);
        }
    }

    pub(super) fn column_press(
        &mut self,
        t: &Targets,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if e.button != MouseButton::Left || e.modifiers != Modifiers::default() {
            return false;
        }
        let Some(hit) = t.hit(e.position) else {
            return false;
        };
        let Some(kind) = hit.action(e.position) else {
            return false;
        };
        if e.click_count == 2 && matches!(kind, Action::Resize(_)) {
            self.settings.markdown_columns.remove(&hit.key);
            self.tools.tables.offsets.remove(&hit.key);
            self.save_settings();
        } else {
            let widths = hit
                .edges
                .windows(2)
                .map(|p| f32::from((p[1] - p[0]).round()) as u16)
                .collect();
            self.tools.tables.drag = Some(Drag {
                hit,
                kind,
                start: e.position.x,
                widths,
            });
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }
    pub(super) fn column_move(&mut self, x: Pixels, end: bool, cx: &mut Context<Self>) -> bool {
        let tables = &mut self.tools.tables;
        let Some(d) = tables.drag.as_mut() else {
            return false;
        };
        let dx = x - d.start;
        let hit = &d.hit;
        match d.kind {
            Action::Resize(i) => {
                d.widths[i] = f32::from(hit.edges[i + 1] - hit.edges[i] + dx)
                    .round()
                    .clamp(MIN, MAX) as u16;
                if end && dx.abs() >= px(1.) {
                    self.settings
                        .markdown_columns
                        .insert(hit.key.clone(), d.widths.clone());
                    self.save_settings();
                }
            }
            Action::Pan => {
                if let Some(thumb) = hit.thumb {
                    let track = (hit.area.size.width - thumb.size.width).max(px(1.));
                    tables.offsets.insert(
                        hit.key.clone(),
                        (hit.shift + dx * (hit.max() / track)).clamp(px(0.), hit.max()),
                    );
                }
            }
        }
        if end && let Some(d) = self.tools.tables.drag.take() {
            self.show_scrollbar(d.hit.key, cx);
        }
        cx.stop_propagation();
        cx.notify();
        true
    }
    pub(in crate::ui) fn cancel_column_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.tools.tables.drag.take() else {
            return false;
        };
        self.tools.tables.offsets.insert(d.hit.key, d.hit.shift);
        cx.notify();
        true
    }
    pub(super) fn column_scroll(
        &mut self,
        t: &Targets,
        e: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) {
        if self.overlay != Overlay::None
            || self.dialog != Dialog::None
            || self.tools.image_prompt.is_some()
        {
            return;
        }
        let dx = e.delta.pixel_delta(px(28.)).x;
        if dx == px(0.) {
            return;
        }
        if let Some(hit) = t.hit(e.position)
            && hit.max() > px(0.5)
        {
            let value = (hit.shift - dx).clamp(px(0.), hit.max());
            self.reveal_column(hit.key, value, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }
}
