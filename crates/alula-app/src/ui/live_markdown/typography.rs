//! The column and type scale must stay stable across the edit lock.
use super::*;

pub(in crate::ui) const MARGIN: f32 = 30.;

// Theme font sizes affect glyphs and line wrapping, never the page frame.
pub(in crate::ui) fn column_width(p: &Settings) -> Option<Pixels> {
    let base = p
        .markdown_base
        .as_ref()
        .map_or(p.markdown_size, |style| style.size);
    (!p.markdown_wide)
        .then(|| px(f32::from(base.clamp(12, 24)) * f32::from(p.markdown_measure.clamp(40, 80))))
}

pub(in crate::ui) fn leading(settings: &Settings) -> f32 {
    settings.markdown_leading.clamp(135, 200) as f32 / 100.
}

pub(in crate::ui) fn heading_scale(depth: u8) -> f32 {
    match depth {
        1 => 1.50,
        2 => 1.32,
        3 => 1.18,
        4 => 1.08,
        _ => 1.,
    }
}

pub(in crate::ui) fn number(levels: &mut [usize; 6], depth: u8) -> String {
    let depth = depth as usize;
    levels[depth - 1] += 1;
    levels[depth..].fill(0);
    let number = levels[..depth]
        .iter()
        .filter(|n| **n != 0)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(".");
    format!("{number}　")
}

impl Document {
    pub(super) fn number_line(
        &self,
        start: usize,
        size: Pixels,
        color: Hsla,
        w: &Window,
    ) -> Option<ShapedLine> {
        let (label, depth) = self.headings.get(&start)?;
        let mut run = w.text_style().to_run(label.len());
        run.color = color;
        run.font.weight = heading_weight(*depth);
        Some(
            w.text_system()
                .shape_line(label.clone(), size, &[run], None),
        )
    }
}

pub(super) fn heading_weight(depth: u8) -> FontWeight {
    match depth {
        1 => FontWeight::BOLD,
        6 => FontWeight::MEDIUM,
        _ => FontWeight::SEMIBOLD,
    }
}
