//! The "spotlight" mask: everything outside the highlight shapes is dimmed.
//!
//! One scanline algorithm serves both the GPU preview and the CPU export, so what you see
//! is what you get. Overlapping highlights are unioned correctly (an even-odd path fill
//! would re-dim the overlap).

use crate::geometry::Rect;

/// A region that stays undimmed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hole {
    Rect(Rect),
    /// An ellipse inscribed in the rectangle.
    Ellipse(Rect),
}

impl Hole {
    fn bounds(&self) -> Rect {
        match *self {
            Hole::Rect(r) | Hole::Ellipse(r) => r,
        }
    }

    /// The horizontal interval this hole covers on the scanline at `y`.
    fn span_at(&self, y: f32) -> Option<(f32, f32)> {
        match *self {
            Hole::Rect(r) => (y >= r.y0 && y < r.y1).then_some((r.x0, r.x1)),
            Hole::Ellipse(r) => {
                let (a, b) = (r.width() * 0.5, r.height() * 0.5);
                if a <= 0.0 || b <= 0.0 {
                    return None;
                }
                let c = r.center();
                let dy = (y - c.y) / b;
                if dy.abs() >= 1.0 {
                    return None;
                }
                let half = a * (1.0 - dy * dy).sqrt();
                Some((c.x - half, c.x + half))
            }
        }
    }
}

/// Writes into `out` the merged, sorted intervals covered by `holes` on scanline `y`,
/// clipped to `[x0, x1)`.
pub fn covered_spans(holes: &[Hole], y: f32, x0: f32, x1: f32, out: &mut Vec<(f32, f32)>) {
    out.clear();
    out.extend(
        holes
            .iter()
            .filter_map(|h| h.span_at(y))
            .map(|(a, b)| (a.max(x0), b.min(x1)))
            .filter(|(a, b)| a < b),
    );
    out.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged = 0;
    for i in 0..out.len() {
        let span = out[i];
        if merged > 0 && span.0 <= out[merged - 1].1 {
            out[merged - 1].1 = out[merged - 1].1.max(span.1);
        } else {
            out[merged] = span;
            merged += 1;
        }
    }
    out.truncate(merged);
}

/// Computes rectangles that together cover `area` minus the union of `holes`.
///
/// Rows are split at every rectangle edge (exact) and every `step` inside ellipses
/// (curve resolution). Consecutive rows with identical gaps are merged into one band, so
/// a rectangle-only mask costs a handful of quads.
pub fn dim_rects(holes: &[Hole], area: Rect, step: f32) -> Vec<Rect> {
    let mut out = Vec::new();
    if area.is_empty() {
        return out;
    }
    if holes.is_empty() {
        out.push(area);
        return out;
    }

    let step = step.max(0.25);
    let mut breaks = vec![area.y0, area.y1];
    for hole in holes {
        let b = hole.bounds();
        let (y0, y1) = (b.y0.clamp(area.y0, area.y1), b.y1.clamp(area.y0, area.y1));
        breaks.extend([y0, y1]);
        if matches!(hole, Hole::Ellipse(_)) {
            let mut y = y0 + step;
            while y < y1 {
                breaks.push(y);
                y += step;
            }
        }
    }
    breaks.sort_unstable_by(f32::total_cmp);
    breaks.dedup_by(|a, b| (*a - *b).abs() < 1e-3);

    let mut covered = Vec::new();
    let mut gaps: Vec<(f32, f32)> = Vec::new();
    let mut band_gaps: Vec<(f32, f32)> = Vec::new();
    let mut band_y0 = area.y0;

    let flush = |out: &mut Vec<Rect>, gaps: &[(f32, f32)], y0: f32, y1: f32| {
        if y1 > y0 {
            out.extend(gaps.iter().map(|&(a, b)| Rect::new(a, y0, b, y1)));
        }
    };

    for w in breaks.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        covered_spans(holes, (y0 + y1) * 0.5, area.x0, area.x1, &mut covered);
        complement(&covered, area.x0, area.x1, &mut gaps);
        if gaps != band_gaps {
            flush(&mut out, &band_gaps, band_y0, y0);
            std::mem::swap(&mut band_gaps, &mut gaps);
            band_y0 = y0;
        }
    }
    flush(&mut out, &band_gaps, band_y0, area.y1);
    out
}

/// The parts of `[x0, x1)` not covered by the sorted, merged `spans`.
pub fn complement(spans: &[(f32, f32)], x0: f32, x1: f32, out: &mut Vec<(f32, f32)>) {
    out.clear();
    let mut x = x0;
    for &(a, b) in spans {
        if a > x {
            out.push((x, a));
        }
        x = x.max(b);
    }
    if x < x1 {
        out.push((x, x1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area_of(rects: &[Rect]) -> f32 {
        rects.iter().map(|r| r.width() * r.height()).sum()
    }

    #[test]
    fn overlapping_spans_merge() {
        let holes = [
            Hole::Rect(Rect::new(10.0, 0.0, 30.0, 10.0)),
            Hole::Rect(Rect::new(20.0, 0.0, 40.0, 10.0)),
            Hole::Rect(Rect::new(50.0, 0.0, 60.0, 10.0)),
        ];
        let mut out = Vec::new();
        covered_spans(&holes, 5.0, 0.0, 100.0, &mut out);
        assert_eq!(out, vec![(10.0, 40.0), (50.0, 60.0)]);
    }

    #[test]
    fn rect_holes_are_exact_and_coalesced() {
        let area = Rect::from_size(100.0, 100.0);
        let holes = [
            Hole::Rect(Rect::new(10.0, 10.0, 50.0, 50.0)),
            Hole::Rect(Rect::new(30.0, 30.0, 70.0, 70.0)), // overlaps the first
        ];
        let rects = dim_rects(&holes, area, 1.0);
        let union = 40.0 * 40.0 * 2.0 - 20.0 * 20.0;
        assert!((area_of(&rects) - (100.0 * 100.0 - union)).abs() < 1e-3);
        assert!(rects.len() <= 9, "bands should coalesce, got {}", rects.len());
    }

    #[test]
    fn ellipse_hole_area_is_close() {
        let area = Rect::from_size(200.0, 200.0);
        let holes = [Hole::Ellipse(Rect::new(50.0, 50.0, 150.0, 150.0))];
        let dimmed = area_of(&dim_rects(&holes, area, 0.5));
        let expected = 200.0 * 200.0 - std::f32::consts::PI * 50.0 * 50.0;
        assert!((dimmed - expected).abs() / expected < 0.01);
    }

    #[test]
    fn no_holes_dims_everything() {
        let area = Rect::from_size(10.0, 10.0);
        assert_eq!(dim_rects(&[], area, 1.0), vec![area]);
    }
}
