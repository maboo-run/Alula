//! Window-independent geometry and CPU painting for the Alula code viewport.
//! Host coordinates are logical pixels. Row numbers here are always zero based.
mod popover;
pub use popover::{Popover, symbol_popover};
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub rows: u32,
    pub row_height: u32,
    pub height: u32,
    pub scroll: u32,
}

impl Viewport {
    /// Include partially visible rows. Keep expansion symmetrical at either edge.
    pub fn visible(self, overscan: u32) -> Range<u32> {
        if self.rows == 0 || self.row_height == 0 || self.height == 0 {
            return 0..0;
        }
        let extent = u64::from(self.rows) * u64::from(self.row_height);
        let top = u64::from(self.scroll).min(extent.saturating_sub(self.height.into()));
        let first = top / u64::from(self.row_height);
        let end = (top + u64::from(self.height)).div_ceil(self.row_height.into());
        (first as u32).saturating_sub(overscan)
            ..(end as u32).saturating_add(overscan).min(self.rows)
    }
}

/// Each physical scanline represents a range, even when several source rows
/// share one pixel. Preserve a change marker inside that range.
#[derive(Default, Clone, Copy)]
struct Sample {
    indent: u8,
    width: u8,
    mark: u8,
}

pub const WIDTH: usize = 54;
pub const MAX_HEIGHT: usize = 4096;

#[derive(Default)]
pub struct Overview {
    rows: u32,
    samples: Vec<Sample>,
    rgba: Vec<u8>,
}

impl Overview {
    /// Sample once on the file worker. Native renderers can draw the compact
    /// scanlines directly, without uploading an RGBA texture on each frame.
    pub fn from_text(text: &str) -> Self {
        let rows = text.split('\n').count() as u32;
        let mut overview = Self::default();
        overview.resize(rows, (rows as usize).min(640));
        for (row, line) in text.split('\n').enumerate() {
            let body = line.trim_start();
            let indent = line[..line.len() - body.len()]
                .chars()
                .take(36)
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum::<usize>();
            overview.sample(
                row as u32,
                (indent / 2).min(36) as u8,
                body.chars().take(96).count().div_ceil(2) as u8,
                0,
            );
        }
        overview
    }
    pub fn scanlines(&self) -> impl ExactSizeIterator<Item = (u8, u8)> + '_ {
        self.samples
            .iter()
            .map(|s| (s.indent, s.width.min(47 - s.indent.min(36))))
    }
    pub fn bucket(&self, row: u32) -> usize {
        (u64::from(row.min(self.rows.saturating_sub(1))) * self.samples.len() as u64
            / u64::from(self.rows.max(1))) as usize
    }
    pub fn resize(&mut self, rows: u32, height: usize) {
        self.rows = rows;
        self.samples.clear();
        self.samples
            .resize(height.min(MAX_HEIGHT), Sample::default());
        self.rgba.resize(self.samples.len() * WIDTH * 4, 0);
    }

    pub fn hit(&self, y: usize) -> Option<u32> {
        if y >= self.samples.len() || self.rows == 0 {
            return None;
        }
        // Use the same bucket boundaries as sample() for dense documents.
        let height = self.samples.len() as u64;
        let rows = u64::from(self.rows);
        let first = (y as u64 * rows).div_ceil(height);
        let past = ((y + 1) as u64 * rows).div_ceil(height);
        Some(if first < past { first } else { first - 1 } as u32)
    }

    pub fn sample(&mut self, row: u32, indent: u8, width: u8, mark: u8) {
        if row >= self.rows || self.samples.is_empty() {
            return;
        }
        let y = (u64::from(row) * self.samples.len() as u64 / u64::from(self.rows)) as usize;
        let dst = &mut self.samples[y];
        if width >= dst.width {
            dst.indent = indent;
            dst.width = width;
        }
        dst.mark = dst.mark.max(mark);
    }

    /// Transparent RGBA output. The host only needs to blit the resulting strip.
    pub fn paint(&mut self, visible: Range<u32>) -> &[u8] {
        self.rgba.fill(0);
        let h = self.samples.len() as u64;
        let n = u64::from(self.rows.max(1));
        let band = (u64::from(visible.start) * h / n)..(u64::from(visible.end) * h).div_ceil(n);
        for (y, s) in self.samples.iter().enumerate() {
            let row = &mut self.rgba[y * WIDTH * 4..(y + 1) * WIDTH * 4];
            let start = 5 + usize::from(s.indent).min(36);
            let end = (start + usize::from(s.width)).min(WIDTH - 2);
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let color = if x < 3 && s.mark != 0 {
                    match s.mark {
                        1 => [24, 171, 123, 255],
                        2 => [230, 142, 54, 255],
                        _ => [95, 105, 226, 255],
                    }
                } else if (start..end).contains(&x) {
                    [106, 135, 174, 168]
                } else if band.contains(&(y as u64)) {
                    [105, 117, 230, 42]
                } else {
                    continue;
                };
                pixel.copy_from_slice(&color);
            }
        }
        &self.rgba
    }
}

/// Unit phase shared by host clocks. The host requests frames only while moving.
/// Reversal keeps the current phase and spends only the untravelled duration.
pub struct Transition {
    phase: f64,
    duration_ms: f64,
    target: f64,
}
impl Transition {
    pub fn new(shown: bool, duration_ms: f64) -> Self {
        let phase = if shown { 1. } else { 0. };
        Self {
            phase,
            duration_ms,
            target: phase,
        }
    }
    pub fn running(&self) -> bool {
        self.phase != self.target
    }
    pub fn advance(&mut self, shown: bool, elapsed_ms: f64, reduced: bool) -> f32 {
        self.target = if shown { 1. } else { 0. };
        if reduced || self.duration_ms <= 0. || !self.running() {
            self.phase = self.target;
        } else {
            let delta = elapsed_ms.max(0.) / self.duration_ms;
            self.phase = (self.phase + delta * (self.target - self.phase).signum()).clamp(0., 1.);
            if (self.phase - self.target).abs() < 1e-6 {
                self.phase = self.target
            }
        }
        reveal(self.phase) as f32
    }
}

/// Reverse from the last presented linear phase, without restarting at an endpoint.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn reveal(phase: f64) -> f64 {
    let t = phase.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use std::cell::RefCell;
    thread_local! {static MAP: RefCell<Overview> = RefCell::default();}

    #[unsafe(no_mangle)]
    pub extern "C" fn visible(
        rows: u32,
        row_height: u32,
        height: u32,
        scroll: u32,
        pad: u32,
        end: bool,
    ) -> u32 {
        let range = Viewport {
            rows,
            row_height,
            height,
            scroll,
        }
        .visible(pad);
        if end { range.end } else { range.start }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn resize(rows: u32, height: usize) {
        MAP.with_borrow_mut(|m| m.resize(rows, height));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn sample(row: u32, indent: u8, width: u8, mark: u8) {
        MAP.with_borrow_mut(|m| m.sample(row, indent, width, mark));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn hit(y: usize) -> u32 {
        MAP.with_borrow(|m| m.hit(y).unwrap_or(u32::MAX))
    }
    /// Borrowed until the next call mutating the map.
    #[unsafe(no_mangle)]
    pub extern "C" fn paint(first: u32, end: u32) -> *const u8 {
        MAP.with_borrow_mut(|m| m.paint(first..end).as_ptr())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_rows_and_large_jumps() {
        let mut v = Viewport {
            rows: 100_000,
            row_height: 20,
            height: 401,
            scroll: 19,
        };
        assert_eq!(v.visible(0), 0..21);
        v.scroll = 1_999_999;
        assert_eq!(v.visible(2), 99977..100000);
        v.height = 0;
        assert!(v.visible(2).is_empty());
    }
    #[test]
    fn collision_keeps_marker_and_reuse_clears_it() {
        let mut o = Overview::default();
        o.resize(100_000, 300);
        o.sample(700, 0, 5, 2);
        o.sample(750, 1, 80, 0);
        let p = WIDTH * 4 * 2;
        assert_eq!(o.paint(0..20)[p], 230);
        assert_eq!(o.hit(2), Some(667));
        assert_eq!(o.hit(300), None);
        o.resize(0, 300);
        assert!(o.paint(0..0).iter().all(|x| *x == 0));
        assert_eq!(o.hit(0), None);
    }
    #[test]
    fn sparse_map_hits_nearest_preceding_line() {
        let mut map = Overview::default();
        map.resize(2, 9);
        assert_eq!(map.hit(3), Some(0));
        assert_eq!(map.hit(4), Some(1));
        assert_eq!(map.hit(8), Some(1));
    }
    #[test]
    fn limit_extreme_inputs() {
        let mut o = Overview::default();
        o.resize(u32::MAX, usize::MAX);
        o.sample(u32::MAX - 1, 255, 255, 1);
        assert_eq!(o.paint(0..u32::MAX).len(), WIDTH * 4 * MAX_HEIGHT);
        assert_eq!(o.hit(0), Some(0));
    }
    #[test]
    fn reversible_motion() {
        assert_eq!(reveal(-1.), 0.);
        assert_eq!(reveal(1.1), 1.);
        assert!((reveal(0.3) + reveal(0.7) - 1.).abs() < 1e-9);
    }
}

#[test]
fn bounded_native_samples_share_click_geometry() {
    let overview = Overview::from_text(&"\t中文 call()\n".repeat(10000));
    assert_eq!(overview.scanlines().len(), 640);
    assert_eq!(overview.scanlines().next(), Some((2, 5)));
    for i in 0..640 {
        assert_eq!(overview.bucket(overview.hit(i).unwrap()), i)
    }
}

#[cfg(test)]
#[test]
fn reversing_sidebar_takes_only_the_elapsed_fraction_and_motion_can_be_disabled() {
    let mut t = Transition::new(true, 200.);
    assert_eq!(t.advance(false, 0., false), 1.);
    let midway = t.advance(false, 80., false);
    assert!(midway > 0.5 && midway < 1.);
    assert_eq!(t.advance(true, 0., false), midway);
    assert!(t.advance(true, 40., false) > midway);
    assert_eq!(t.advance(true, 40., false), 1.);
    assert!(!t.running());
    assert_eq!(t.advance(false, 0., true), 0.);
    assert!(!t.running());
}
