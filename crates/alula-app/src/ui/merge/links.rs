//! Draw from the real source span to the live result, including zero-line
//! deletions. Clipping the curves, rather than clamping their ends to the
//! viewport, keeps them attached during scrolling.
use super::viewport;
use gpui::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, point, px};
use std::ops::Range;

pub(super) fn band(rows: &Range<usize>, top: Pixels, line: Pixels) -> Range<Pixels> {
    let start = px(viewport::READER_INSET) + rows.start * line - top;
    start..start + (rows.len() * line).max(px(2.))
}

// The unused side appends at a line boundary, not across the chosen text.
pub(super) fn destination(
    rows: &Range<usize>,
    top: Pixels,
    line: Pixels,
    append: bool,
) -> Range<Pixels> {
    if append {
        let y = px(viewport::READER_INSET) + rows.end * line - top;
        y - px(1.)..y + px(1.)
    } else {
        band(rows, top, line)
    }
}

pub(super) const BUTTON: f32 = 16.;
pub(super) const RAIL: f32 = 50.;

pub(super) struct Ribbon {
    source: Range<Pixels>,
    result: Range<Pixels>,
    pub button_top: Option<Pixels>,
}

impl Ribbon {
    pub fn new(source: Range<Pixels>, result: Range<Pixels>, height: Pixels, append: bool) -> Self {
        let bridge = if append {
            source.clone()
        } else {
            (source.start + result.start) / 2. ..(source.end + result.end) / 2.
        };
        let start = bridge.start.max(px(0.));
        let end = bridge.end.min(height);
        let button = px(BUTTON);
        let button_top = (end > start && height >= button)
            .then(|| ((start + end - button) / 2.).clamp(px(0.), height - button));
        Self {
            source,
            result,
            button_top,
        }
    }

    fn edges(&self, bounds: Bounds<Pixels>, left: bool) -> [Edge; 2] {
        let (from, to) = if left {
            (&self.source, &self.result)
        } else {
            (&self.result, &self.source)
        };
        let y = bounds.top();
        [
            edge(
                point(bounds.left(), y + from.start),
                point(bounds.right(), y + to.start),
                self.button_top.map(|top| y + top - px(1.)),
                true,
            ),
            edge(
                point(bounds.left(), y + from.end),
                point(bounds.right(), y + to.end),
                self.button_top.map(|top| y + top + px(BUTTON + 1.)),
                false,
            ),
        ]
    }
}

pub(super) fn insertion_line(bounds: Bounds<Pixels>, tip: Range<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.left(), bounds.top() + tip.start),
        gpui::size(bounds.size.width, tip.end - tip.start),
    )
}

// Three joined cubic Béziers, sharing the points at the two button margins.
type Edge = [Point<Pixels>; 10];

fn edge(start: Point<Pixels>, end: Point<Pixels>, limit: Option<Pixels>, upper: bool) -> Edge {
    let width = end.x - start.x;
    let margin = (width / 2. - px(BUTTON + 1.)).max(px(1.));
    let span = width - 2. * margin;
    // Sample a single smoothstep across the rail. Only move the two inner
    // knots if the curve would pass through the buttons.
    let t = margin / width;
    let rise = (end.y - start.y) * (t * t * (3. - 2. * t));
    let clear = |y: Pixels| match limit {
        Some(bound) if upper => y.min(bound),
        Some(bound) => y.max(bound),
        None => y,
    };
    let a = point(start.x + margin, clear(start.y + rise));
    let b = point(end.x - margin, clear(end.y - rise));
    // Match slopes on both sides of each knot. Limit them after moving
    // a knot so the middle control points stay outside the button area.
    let slope = (end.y - start.y) / width * 6. * t * (1. - t);
    let middle = (b.y - a.y) / span;
    let tangent = |side: f32| {
        if side * middle <= 0. {
            0.
        } else {
            middle.signum() * slope.abs().min(middle.abs()).min(2. * side.abs())
        }
    };
    let left = tangent((a.y - start.y) / margin);
    let right = tangent((end.y - b.y) / margin);
    let handle = |dx: Pixels, dy: f32| point(dx / 3., dx / 3. * dy);
    [
        start,
        start + handle(margin, 0.),
        a - handle(margin, left),
        a,
        a + handle(span, left),
        b - handle(span, right),
        b,
        b + handle(margin, right),
        end - handle(margin, 0.),
        end,
    ]
}

fn trace(path: &mut PathBuilder, points: &Edge) {
    for &[a, b, end] in points[1..].as_chunks::<3>().0 {
        path.cubic_bezier_to(end, a, b);
    }
}

pub(super) fn paint(
    bounds: Bounds<Pixels>,
    ribbon: Ribbon,
    left: bool,
    tint: Hsla,
    strong: bool,
    w: &mut Window,
) {
    if bounds.size.width <= px(2.) || bounds.size.height <= px(0.) {
        return;
    }
    let [upper, mut lower] = ribbon.edges(bounds, left);
    lower.reverse();
    let mut fill = PathBuilder::fill();
    fill.move_to(upper[0]);
    trace(&mut fill, &upper);
    fill.line_to(lower[0]);
    trace(&mut fill, &lower);
    fill.close();
    if let Ok(path) = fill.build() {
        w.paint_path(path, tint.opacity(if strong { 0.20 } else { 0.105 }));
    }
    let mut lines = PathBuilder::stroke(px(1.));
    for points in [&upper, &lower] {
        lines.move_to(points[0]);
        trace(&mut lines, points);
    }
    if let Ok(path) = lines.build() {
        w.paint_path(path, tint.opacity(if strong { 0.80 } else { 0.48 }));
    }
}

#[test]
fn merge_link_edges_follow_both_documents() {
    let h = px(21.);
    let selected = destination(&(208..210), px(200.) * 21., h, false);
    let append = destination(&(208..210), px(200.) * 21., h, true);
    let other = band(&(211..216), px(203.) * 21., h);
    assert_eq!(append, selected.end - px(1.)..selected.end + px(1.));
    let ribbon = Ribbon::new(other.clone(), append.clone(), px(500.), true);
    assert_eq!(
        ribbon.button_top.unwrap() + px(BUTTON / 2.),
        (other.start + other.end) / 2.
    );
    let bounds = Bounds::new(point(px(200.), px(100.)), gpui::size(px(333.), px(500.)));
    let line = insertion_line(bounds, append);
    assert_eq!((line.left(), line.right()), (bounds.left(), bounds.right()));
    assert_eq!(line.center().y, bounds.top() + selected.end);
    // Single line taper, zero-line side and clipping at the very top.
    for rows in [0..1, 0..0] {
        for scroll in [px(0.), px(9.)] {
            let source = band(&rows, scroll, h);
            let tip = destination(&rows, scroll, h, true);
            let r = Ribbon::new(source, tip, px(300.), true);
            let y = r.button_top.unwrap();
            for left in [true, false] {
                let rail = Bounds::new(point(px(0.), px(0.)), gpui::size(px(RAIL), px(300.)));
                let [above, below] = r.edges(rail, left);
                let i = if left { 9 } else { 0 };
                assert_eq!((above[i].y, below[i].y), (r.result.start, r.result.end));
                for i in 3..=6 {
                    assert!(above[i].y <= y && below[i].y >= y + px(BUTTON));
                }
            }
        }
    }
    let left = band(&(3..4), px(10.5), h);
    let middle = band(&(5..8), px(31.5), h);
    for (a, b) in [(&left, &middle), (&middle, &left)] {
        assert_eq!(
            Ribbon::new(a.clone(), b.clone(), px(500.), false).button_top,
            Some(px(92. - BUTTON / 2.))
        );
    }
    assert_eq!(
        Ribbon::new(left.clone(), middle.clone(), px(50.), false).button_top,
        None
    );
    assert_eq!(left, px(60.5)..px(81.5));
    assert_eq!(middle, px(81.5)..px(144.5));
    assert_eq!(band(&(3..3), px(71.), h), px(0.)..px(2.));
    assert_eq!(band(&(3..4), px(81.5), h), px(-10.5)..px(10.5));
}

#[test]
fn merge_curves_clear_controls_without_a_flat_step() {
    // A one-line result facing four incoming lines, in either direction.
    for (from, to) in [(21., 84.), (84., 21.)] {
        let a = point(px(0.), px(from));
        let b = point(px(RAIL), px(to));
        let points = edge(a, b, Some(px(35.25)), false);
        assert_eq!((points[0], points[9]), (a, b));
        assert_eq!(points[1].y, a.y);
        assert_eq!(points[8].y, b.y);
        assert!(points[3..=6].iter().all(|p| p.y >= px(35.25)));
        assert!(points[3..=6].windows(2).all(|p| if from < to {
            p[0].y < p[1].y
        } else {
            p[0].y > p[1].y
        }));
        for i in [3, 6] {
            let left = points[i] - points[i - 1];
            let right = points[i + 1] - points[i];
            assert!((left.y / left.x - right.y / right.x).abs() < 0.001);
        }
    }
}
