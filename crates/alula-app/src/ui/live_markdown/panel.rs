//! Shared code and disclosure surface. In the editor only the first and last visible
//! edges of a block get corners. Interior rows meet without divider lines.
use super::*;
use alula_platform::i18n::tr;

pub(super) const INSET: f32 = 16.;
const RADIUS: f32 = 10.;

pub(in crate::ui) struct Panel {
    pub(super) background: Hsla,
    outline: Hsla,
    pub(super) label: Hsla,
}

impl Panel {
    pub(in crate::ui) fn new(dark: bool) -> Self {
        let (bg, edge, label) = if dark {
            (0x20252e, 0x343d49, 0xa6b6cd)
        } else {
            (0xf6f8fc, 0xe0e6ef, 0x536583)
        };
        Self {
            background: rgb(bg).into(),
            outline: rgb(edge).into(),
            label: rgb(label).into(),
        }
    }

    pub(in crate::ui) fn preview(&self, size: Pixels) -> StyleRefinement {
        div()
            .bg(self.background)
            .border_1()
            .border_color(self.outline)
            .rounded(px(RADIUS))
            .px(px(INSET))
            .pr(px(40.))
            .py(px(12.))
            .text_size(size * 0.92)
            .style()
            .clone()
    }

    pub(super) fn editor(dark: bool, background: Option<Hsla>) -> Self {
        let mut panel = Self::new(dark);
        if let Some(bg) = background {
            panel.background = bg;
        }
        panel
    }

    pub(super) fn row(
        &self,
        mut b: Bounds<Pixels>,
        first: bool,
        last: bool,
        compact: bool,
    ) -> PaintQuad {
        let top = if first { px(RADIUS) } else { px(0.) };
        let bottom = if last { px(RADIUS) } else { px(0.) };
        if compact {
            let end = b.bottom();
            b.size.height = px(12.).min(b.size.height);
            if first {
                b.origin.y = end - b.size.height;
            }
        }
        fill(b, self.background)
            .corner_radii(Corners {
                top_left: top,
                top_right: top,
                bottom_left: bottom,
                bottom_right: bottom,
            })
            .border_widths(Edges {
                top: if first { px(1.) } else { px(0.) },
                bottom: if last { px(1.) } else { px(0.) },
                left: px(1.),
                right: px(1.),
            })
            .border_color(self.outline)
    }
}

// Both renderers use the Markdown parser's code value (no info string or fences).
pub(in crate::ui) fn copy_button(
    body: SharedString,
    visible_index: Option<usize>,
) -> impl IntoElement {
    let id = body.as_ptr() as usize;
    let len = body.len();
    Button::new(("code-copy", id))
        .debug_selector(|| match visible_index {
            Some(i) => format!("live-code-copy-{i}"),
            None => format!("preview-code-copy-{len}"),
        })
        .xsmall()
        .ghost()
        .icon(IconName::Copy)
        .tooltip(tr("复制代码"))
        .disabled(body.is_empty())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(body.to_string()));
        })
}
