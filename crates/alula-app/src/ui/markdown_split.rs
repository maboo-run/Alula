//! The source pane owns editing, history and saves. The disposable mirror
//! gets a complete snapshot only when its matching projection is ready.
use super::*;
use gpui_component::input::RopeExt;
use std::{cell::Cell, rc::Rc};

pub(super) struct Split {
    pub reader: Entity<InputState>,
    pub previous: Option<media::Rendered>,
    pub pending: Option<SharedString>,
    displayed: Option<Arc<live_markdown::Document>>,
    scroll: Rc<Cell<Option<Scroll>>>,
}

#[derive(Clone, Copy)]
struct Scroll {
    offsets: [Pixels; 2],
    cursor: usize,
    following: Option<usize>,
}

impl Workspace {
    pub(super) fn toggle_markdown_split(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(split) = self.tools.split.take() {
            self.rendered = split.previous;
            if self.rendered.is_none() {
                self.tools.live = None;
                self.tools.live_task = None;
            }
        } else {
            let pending = self
                .tools
                .live
                .is_some()
                .then(|| self.reader.read(cx).value());
            self.tools.controls = Default::default();
            self.tools.split = Some(Split {
                reader: Self::new_preview(w, cx),
                previous: self.rendered.take(),
                pending,
                displayed: None,
                scroll: Default::default(),
            });
        }
        if self.tools.editing {
            self.reader.update(cx, |r, cx| r.focus(w, cx));
        } else {
            self.focus.focus(w);
        }
        cx.notify();
    }

    pub(super) fn split_markdown(
        &self,
        split: &Split,
        doc: Arc<live_markdown::Document>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = |id: &'static str| {
            div()
                .debug_selector(move || id.into())
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
        };
        let readers = [self.reader.clone(), split.reader.clone()];
        let scroll = split.scroll.clone();
        div()
            .flex()
            .relative()
            .size_full()
            .child(pane("markdown-split-source").child(self.reader_view(false, cx)))
            .child(
                pane("markdown-split-preview")
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .child(self.live_editor(doc, cx)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, cx| {
                        synchronize(&readers, &scroll, cx);
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    pub(super) fn split_position(&mut self, offset: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.reader.update(cx, |r, cx| {
            let pos = r.text().offset_to_position(offset.min(r.text().len()));
            r.set_cursor_position(pos, w, cx);
        });
    }
}

impl Split {
    pub(super) fn project(
        &mut self,
        doc: Arc<live_markdown::Document>,
        parsing: bool,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Arc<live_markdown::Document> {
        // A long draft may change many times before one parse completes.
        // Never apply the old byte ranges to a partially updated mirror.
        if parsing && let Some(previous) = &self.displayed {
            return previous.clone();
        }
        if let Some(text) = self.pending.take() {
            self.reader.update(cx, |r, cx| r.set_value(text, w, cx));
            self.scroll.set(None);
        }
        if self
            .displayed
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &doc))
        {
            self.scroll.set(None);
            self.displayed = Some(doc.clone());
        }
        doc
    }
}

// Compare source rows after both layouts. Pixel offsets cannot be shared
// between wrapped code and rendered headings, images, tables and fences.
fn synchronize(readers: &[Entity<InputState>; 2], state: &Cell<Option<Scroll>>, cx: &mut App) {
    let offsets = [
        readers[0].read(cx).scroll_top(),
        readers[1].read(cx).scroll_top(),
    ];
    let cursor = readers[0].read(cx).cursor();
    let previous = state.replace(Some(Scroll {
        offsets,
        cursor,
        following: None,
    }));
    let from = if let Some(prev) = previous {
        if (prev.following != Some(0) && prev.offsets[0] != offsets[0]) || prev.cursor != cursor {
            0
        } else if prev.following != Some(1) && prev.offsets[1] != offsets[1] {
            1
        } else {
            return;
        }
    } else {
        0
    };
    let to = 1 - from;
    let driver = readers[from].read(cx);
    let Some((first, edges)) = driver.visible_code_rows() else {
        return;
    };
    if edges.len() < 2 {
        return;
    }
    let line = edges
        .partition_point(|&y| y <= px(0.))
        .saturating_sub(1)
        .min(edges.len() - 2);
    // The last screenful can contain different numbers of logical rows.
    // Align the bottom edges so newly appended content is always visible.
    let at_end = offsets[from] > px(0.) && offsets[from] + px(1.) >= driver.vertical_scroll_limit();
    let row = if at_end { usize::MAX } else { first + line };
    let within = (-edges[line])
        .max(px(0.))
        .min(readers[to].read(cx).code_viewport().1);
    state.set(Some(Scroll {
        offsets,
        cursor,
        following: Some(to),
    }));
    let reader = readers[to].clone();
    cx.defer(move |cx| {
        reader.update(cx, |r, cx| {
            r.restore_viewport_row(row, within);
            cx.notify();
        });
    });
}
