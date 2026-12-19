//! Framework-agnostic geometry in *image pixel* space.
//!
//! Everything the user creates is stored in the coordinate space of the captured image
//! (physical pixels). This keeps export exact and independent of the display scale factor;
//! the view converts to logical pixels only when painting.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// An axis-aligned rectangle with `x0 <= x1` and `y0 <= y1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub fn from_size(width: f32, height: f32) -> Self {
        Self::new(0.0, 0.0, width, height)
    }

    /// Normalized rectangle spanned by two arbitrary corners.
    pub fn from_corners(a: Pt, b: Pt) -> Self {
        Self::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn center(&self) -> Pt {
        Pt::new((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5)
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0.0 || self.height() <= 0.0
    }

    /// Half-open containment: `[x0, x1) × [y0, y1)`.
    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x0 && p.x < self.x1 && p.y >= self.y0 && p.y < self.y1
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let r = Rect::new(
            self.x0.max(other.x0),
            self.y0.max(other.y0),
            self.x1.min(other.x1),
            self.y1.min(other.y1),
        );
        if r.is_empty() { Rect::default() } else { r }
    }

    pub fn clamp_point(&self, p: Pt) -> Pt {
        Pt::new(p.x.clamp(self.x0, self.x1), p.y.clamp(self.y0, self.y1))
    }

    /// Grows (or shrinks, for negative `d`) the rectangle on every side.
    pub fn inflate(&self, d: f32) -> Rect {
        Rect::new(self.x0 - d, self.y0 - d, self.x1 + d, self.y1 + d)
    }

    /// Snaps outward to whole pixels and clamps to `bounds`.
    pub fn to_pixels(self, bounds: &Rect) -> PixelRect {
        let r = self.intersect(bounds);
        let x0 = r.x0.floor().max(0.0) as u32;
        let y0 = r.y0.floor().max(0.0) as u32;
        let x1 = r.x1.ceil().max(0.0) as u32;
        let y1 = r.y1.ceil().max(0.0) as u32;
        PixelRect { x: x0, y: y0, width: x1.saturating_sub(x0), height: y1.saturating_sub(y0) }
    }
}

/// An integer pixel region inside an image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Pt {
    pub fn dist(self, o: Pt) -> f32 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

/// Bounding box of a point set (empty for no points).
pub fn bounds_of(points: &[Pt]) -> Rect {
    let mut it = points.iter();
    let Some(&first) = it.next() else { return Rect::default() };
    it.fold(Rect::new(first.x, first.y, first.x, first.y), |r, p| {
        Rect::new(r.x0.min(p.x), r.y0.min(p.y), r.x1.max(p.x), r.y1.max(p.y))
    })
}

/// Distance from `p` to the segment `a`–`b`.
pub fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.dist(Pt::new(a.x + t * dx, a.y + t * dy))
}

/// Even-odd coverage spans of `poly` on the horizontal line `y`, as sorted `(x0, x1)` pairs.
pub fn polygon_spans(poly: &[Pt], y: f32, out: &mut Vec<(f32, f32)>) {
    out.clear();
    let mut xs: Vec<f32> = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > y) != (b.y > y) {
            xs.push((b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x);
        }
    }
    xs.sort_by(f32::total_cmp);
    out.extend(xs.as_chunks::<2>().0.iter().map(|[a, b]| (*a, *b)));
}

/// Moves `b` so the segment from `a` points at the nearest multiple of 15° (Shift for lines;
/// a protractor without the props).
pub fn snap_angle(a: Pt, b: Pt) -> Pt {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    let step = 15f32.to_radians();
    let angle = (dy.atan2(dx) / step).round() * step;
    Pt::new(a.x + len * angle.cos(), a.y + len * angle.sin())
}

/// Returns `b` moved so that the rectangle spanned by `a` and the result is a square
/// (used for Shift-constrained drawing: squares and circles).
pub fn constrain_square(a: Pt, b: Pt) -> Pt {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let side = dx.abs().max(dy.abs());
    Pt::new(a.x + side.copysign(dx), a.y + side.copysign(dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_normalize() {
        let r = Rect::from_corners(Pt::new(10.0, 2.0), Pt::new(4.0, 8.0));
        assert_eq!(r, Rect::new(4.0, 2.0, 10.0, 8.0));
    }

    #[test]
    fn to_pixels_snaps_outward_and_clamps() {
        let bounds = Rect::from_size(100.0, 50.0);
        let p = Rect::new(-3.0, 1.5, 20.2, 70.0).to_pixels(&bounds);
        assert_eq!(p, PixelRect { x: 0, y: 1, width: 21, height: 49 });
    }

    #[test]
    fn polygon_helpers() {
        let tri = [Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(0.0, 10.0)];
        let mut spans = Vec::new();
        polygon_spans(&tri, 5.0, &mut spans);
        assert_eq!(spans, vec![(0.0, 5.0)]);
        assert_eq!(bounds_of(&tri), Rect::new(0.0, 0.0, 10.0, 10.0));
    }

    #[test]
    fn segment_distance_and_angle_snap() {
        let d = dist_to_segment(Pt::new(5.0, 3.0), Pt::new(0.0, 0.0), Pt::new(10.0, 0.0));
        assert!((d - 3.0).abs() < 1e-5);
        let s = snap_angle(Pt::new(0.0, 0.0), Pt::new(10.0, 1.0));
        assert!(s.y.abs() < 1e-4 && (s.x - 10.0499).abs() < 1e-3);
    }

    #[test]
    fn square_constraint_keeps_direction() {
        let b = constrain_square(Pt::new(10.0, 10.0), Pt::new(4.0, 30.0));
        assert_eq!(b, Pt::new(-10.0, 30.0));
    }
}
