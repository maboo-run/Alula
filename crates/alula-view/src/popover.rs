//! Placement is deterministic and shared by pointer and keyboard navigation.
#[derive(Debug, Clone, Copy)]
pub struct Popover {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
pub fn symbol_popover(viewport: [f32; 2], caret: [f32; 3], items: usize) -> Popover {
    let [width, height] = viewport;
    let [x, y, line] = caret;
    let edge = 12.;
    let width_available = (width - 2. * edge).max(0.);
    let w = width_available.min(920.);
    let below = (height - edge - y - line - 4.).max(0.);
    let above = (y - edge - 4.).max(0.);
    // Choose the side for a full list before we know how many results will
    // arrive. The smaller loading card can then expand away from the caret.
    let height_for = |rows: usize| 72. + rows.min(8) as f32 * 30.;
    let ideal = height_for(items);
    let up = below < height_for(8) && above > below;
    let h = ideal
        .min(if up { above } else { below })
        .min((height - 2. * edge).max(0.));
    let top = if up { y - h - 4. } else { y + line + 4. };
    Popover {
        x: (x - 18.).clamp(edge, (width - w - edge).max(edge)),
        y: top.clamp(edge, (height - h - edge).max(edge)),
        width: w,
        height: h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_and_results_stay_on_the_same_side_of_the_caret() {
        let place = |rows| symbol_popover([950., 500.], [435., 278., 22.], rows);
        let (loading, results) = (place(3), place(16));
        assert_eq!(loading.y + loading.height, results.y + results.height);
        assert_eq!(loading.width, results.width);
    }

    #[test]
    fn candidates_follow_line_and_flip_above_the_bottom_edge() {
        let a = symbol_popover([1440., 900.], [402., 290., 22.], 3);
        assert_eq!(a.y, 316.);
        assert_eq!(a.height, 162.);
        let b = symbol_popover([620., 470.], [600., 407., 20.], 1000);
        assert!(b.x >= 12. && b.x + b.width <= 608.);
        assert!(b.y >= 12. && b.y + b.height < 407.);
        assert!(b.height <= 312.);
    }
}
