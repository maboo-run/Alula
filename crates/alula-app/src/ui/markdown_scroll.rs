//! Keep the first visible source row across projection changes. At the end
//! of a long document, follow the bottom when late images change height.
use super::*;
use gpui_component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarShow};

/// The document column can be much narrower than its pane. Keep the track
/// outside text hit testing, in the 16 px reserved beside the change marks.
fn track(bar: Scrollbar, id: &'static str) -> Div {
    div()
        .debug_selector(move || id.into())
        .absolute()
        .top_4()
        .right_0()
        .w(px(viewport::SCROLLBAR_TRACK))
        .child(bar.id(id).scrollbar_show(ScrollbarShow::Always))
}

// Search and Git snapshots are virtual block lists. Use the measured height
// of each known block and a paragraph estimate only for untouched blocks.
#[derive(Clone)]
struct Preview {
    list: ListState,
    estimate: Pixels,
}

impl ScrollbarHandle for Preview {
    fn offset(&self) -> Point<Pixels> {
        point(px(0.), -self.list.estimated_scroll_extent(self.estimate).0)
    }

    fn content_size(&self) -> Size<Pixels> {
        size(px(0.), self.list.estimated_scroll_extent(self.estimate).1)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.list.scroll_to_estimated(-offset.y, self.estimate);
    }
}

pub(super) fn preview_track(list: ListState, leading: Pixels, id: &'static str) -> Div {
    let preview = Preview {
        list,
        estimate: leading * 2.,
    };
    track(Scrollbar::vertical(&preview), id).bottom_4()
}

pub(super) fn live_track(reader: &Entity<InputState>, cx: &Context<Workspace>) -> Div {
    let input = reader.read(cx);
    let height = input.code_viewport().2;
    let limit = input.vertical_scroll_limit();
    let bar = input
        .vertical_scrollbar()
        .map(|bar| track(bar, "markdown-scrollbar").h(height));
    let reader = reader.clone();
    let view = cx.entity_id();
    div().absolute().inset_0().children(bar).child(
        canvas(
            |_, _, _| (),
            move |_, _, _, cx| {
                // Input commits its geometry during paint. Refresh the track once
                // after opening or reflow, including an active diagram below it.
                let input = reader.read(cx);
                if (height, limit) != (input.code_viewport().2, input.vertical_scroll_limit()) {
                    cx.defer(move |cx| cx.notify(view));
                }
            },
        )
        .absolute()
        .inset_0(),
    )
}

impl Workspace {
    pub(super) fn hold_live_row(&self, cx: &mut Context<Self>) {
        if self.tools.split.is_some()
            || self.rendered.is_some()
            || !self.reader.read(cx).code_folds().is_empty()
        {
            let reader = self
                .tools
                .split
                .as_ref()
                .map_or(&self.reader, |s| &s.reader);
            reader.update(cx, |input, _| {
                if let Some((rows, end)) = input.viewport_rows()
                    && let Some(&top) = rows.last()
                {
                    input.restore_viewport_row(if end { usize::MAX } else { rows.len() - 1 }, -top);
                }
            });
        }
    }
}
