//! Rasterizes each committed shape, once, into a small sprite.
//!
//! The same sprite is drawn by the GPU preview and blended by the CPU export, so what you
//! see is exactly what you get, and there is only one renderer to maintain. Vector marks use
//! tiny-skia; text and colour emoji go through the platform text stack (DirectWrite).
//!
//! Sprites are straight-alpha BGRA, which is what GPUI's image pipeline blends.

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

use crate::{
    geometry::{Pt, Rect, bounds_of},
    model::{Mark, Shape},
};

/// A rendered shape, positioned in image pixels.
#[derive(Debug)]
pub struct Sprite {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Straight (not premultiplied) alpha, BGRA order.
    pub bgra: Vec<u8>,
}

/// The screenshot, for marks that sample it (blur).
pub struct Base<'a> {
    pub bgra: &'a [u8],
    pub width: u32,
    pub height: u32,
}

/// Image pixels per logical pixel is folded into the shape's stroke; this is the shadow
/// geometry in units of stroke-independent image pixels.
const SHADOW_OFFSET: f32 = 3.0;
const SHADOW_RADIUS: f32 = 4.0;
const SHADOW_ALPHA: f32 = 0.45;
/// Highlighter: width multiple of the stroke and opacity.
const HIGHLIGHTER_WIDTH: f32 = 4.0;
const HIGHLIGHTER_ALPHA: f32 = 0.4;
/// The text face; the overlay's live text preview uses the same family.
pub const TEXT_FONT: &str = "Segoe UI";
pub const EMOJI_FONT: &str = "Segoe UI Emoji";

pub fn rasterize(shape: &Shape, base: &Base, scale: f32) -> Option<Sprite> {
    match &shape.mark {
        Mark::Blur { rect } => blur(base, *rect, scale),
        Mark::Bar { rect } => {
            let (x, y, w, h) = snap(*rect)?;
            let [r, g, b] = split(shape.rgb);
            Some(Sprite {
                x,
                y,
                width: w,
                height: h,
                bgra: [b, g, r, 255].repeat((w * h) as usize),
            })
        }
        _ => vector(shape, scale),
    }
}

fn snap(r: Rect) -> Option<(i32, i32, u32, u32)> {
    let (x0, y0) = (r.x0.round() as i32, r.y0.round() as i32);
    let (x1, y1) = (r.x1.round() as i32, r.y1.round() as i32);
    (x1 > x0 && y1 > y0).then(|| (x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
}

fn split(rgb: u32) -> [u8; 3] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}

fn paint(rgb: u32, alpha: f32) -> Paint<'static> {
    let [r, g, b] = split(rgb);
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8));
    p.anti_alias = true;
    p
}

fn stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

/// Renders vector marks (and text) into a pixmap covering the mark plus padding.
fn vector(shape: &Shape, scale: f32) -> Option<Sprite> {
    let s = shape.stroke.max(1.0);
    let shadow_pad = if shape.shadow { (SHADOW_OFFSET + SHADOW_RADIUS * 2.0) * scale } else { 0.0 };

    // The pixmap holding the mark, and where its top-left sits in image pixels.
    let (mut pix, mut origin) = match &shape.mark {
        Mark::Text { at, text, size } => {
            let (w, h, pbgra) = crate::platform::render_text(text, TEXT_FONT, *size, shape.rgb)?;
            text_pixmap(*at, w, h, pbgra)?
        }
        Mark::Sticker { center, emoji, size } => {
            let (w, h, pbgra) = crate::platform::render_text(emoji, EMOJI_FONT, *size, 0)?;
            let at = Pt::new(center.x - w as f32 / 2.0, center.y - h as f32 / 2.0);
            text_pixmap(at, w, h, pbgra)?
        }
        mark => {
            let extent = match mark {
                Mark::Rect { rect, .. } | Mark::Ellipse { rect, .. } => *rect,
                Mark::Line { from, to, .. } => Rect::from_corners(*from, *to),
                Mark::Pen { points, .. } => bounds_of(points),
                _ => return None,
            };
            let pad = match mark {
                Mark::Pen { highlighter: true, .. } => s * HIGHLIGHTER_WIDTH,
                Mark::Line { arrow: true, .. } => arrow_head(s) * 1.2,
                _ => s,
            } + 2.0;
            let outer = extent.inflate(pad);
            let origin = Pt::new(outer.x0.floor(), outer.y0.floor());
            let w = (outer.x1.ceil() - origin.x).max(1.0) as u32;
            let h = (outer.y1.ceil() - origin.y).max(1.0) as u32;
            let mut pix = Pixmap::new(w, h)?;
            draw_vector(&mut pix, mark, shape.rgb, s, origin);
            (pix, origin)
        }
    };

    if shape.shadow {
        let (p, o) = with_shadow(&pix, origin, shadow_pad, scale)?;
        pix = p;
        origin = o;
    }
    Some(to_sprite(&pix, origin))
}

fn text_pixmap(at: Pt, w: u32, h: u32, mut pbgra: Vec<u8>) -> Option<(Pixmap, Pt)> {
    // DirectWrite gives premultiplied BGRA; tiny-skia wants premultiplied RGBA.
    for p in pbgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let pix = Pixmap::from_vec(pbgra, tiny_skia::IntSize::from_wh(w, h)?)?;
    Some((pix, Pt::new(at.x.round(), at.y.round())))
}

fn arrow_head(stroke: f32) -> f32 {
    (stroke * 4.0).max(12.0)
}

fn draw_vector(pix: &mut Pixmap, mark: &Mark, rgb: u32, s: f32, origin: Pt) {
    let t = Transform::from_translate(-origin.x, -origin.y);
    match mark {
        Mark::Rect { rect, fill } | Mark::Ellipse { rect, fill } => {
            let Some(r) = tiny_skia::Rect::from_ltrb(rect.x0, rect.y0, rect.x1, rect.y1) else {
                return;
            };
            let path = match mark {
                Mark::Rect { .. } => PathBuilder::from_rect(r),
                _ => match PathBuilder::from_oval(r) {
                    Some(p) => p,
                    None => return,
                },
            };
            if *fill > 0.0 {
                pix.fill_path(&path, &paint(rgb, *fill), FillRule::Winding, t, None);
            }
            let mut st = stroke(s);
            if matches!(mark, Mark::Rect { .. }) {
                st.line_join = LineJoin::Miter;
            }
            pix.stroke_path(&path, &paint(rgb, 1.0), &st, t, None);
        }
        Mark::Line { from, to, arrow } => {
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let len = dx.hypot(dy).max(f32::EPSILON);
            let (ux, uy) = (dx / len, dy / len);
            let head = if *arrow { arrow_head(s).min(len) } else { 0.0 };
            // Stop the shaft inside the head so the round cap doesn't poke through the tip.
            let end = Pt::new(to.x - ux * head * 0.8, to.y - uy * head * 0.8);
            let mut pb = PathBuilder::new();
            pb.move_to(from.x, from.y);
            pb.line_to(end.x, end.y);
            if let Some(path) = pb.finish() {
                pix.stroke_path(&path, &paint(rgb, 1.0), &stroke(s), t, None);
            }
            if *arrow {
                let half = head * 0.45;
                let base = Pt::new(to.x - ux * head, to.y - uy * head);
                let mut pb = PathBuilder::new();
                pb.move_to(to.x, to.y);
                pb.line_to(base.x - uy * half, base.y + ux * half);
                pb.line_to(base.x + uy * half, base.y - ux * half);
                pb.close();
                if let Some(path) = pb.finish() {
                    pix.fill_path(&path, &paint(rgb, 1.0), FillRule::Winding, t, None);
                }
            }
        }
        Mark::Pen { points, highlighter } => {
            let (width, alpha) =
                if *highlighter { (s * HIGHLIGHTER_WIDTH, HIGHLIGHTER_ALPHA) } else { (s, 1.0) };
            let mut pb = PathBuilder::new();
            let Some(first) = points.first() else { return };
            pb.move_to(first.x, first.y);
            if points.len() == 1 {
                pb.line_to(first.x + 0.01, first.y); // a dot
            }
            for p in &points[1..] {
                pb.line_to(p.x, p.y);
            }
            if let Some(path) = pb.finish() {
                let mut st = stroke(width);
                if *highlighter {
                    st.line_cap = LineCap::Square;
                }
                pix.stroke_path(&path, &paint(rgb, alpha), &st, t, None);
            }
        }
        _ => {}
    }
}

/// Adds a soft drop shadow under `pix`, growing it by `pad`.
fn with_shadow(pix: &Pixmap, origin: Pt, pad: f32, scale: f32) -> Option<(Pixmap, Pt)> {
    let pad = pad.ceil() as u32;
    let (w, h) = (pix.width() + pad * 2, pix.height() + pad * 2);
    let mut alpha = vec![0f32; (w * h) as usize];
    let off = (SHADOW_OFFSET * scale).round() as u32;
    for y in 0..pix.height() {
        for x in 0..pix.width() {
            let a = pix.data()[((y * pix.width() + x) * 4 + 3) as usize];
            alpha[((y + pad + off) * w + x + pad + off) as usize] = a as f32 / 255.0;
        }
    }
    let r = (SHADOW_RADIUS * scale).round().max(1.0) as usize;
    for _ in 0..3 {
        box_blur(&mut alpha, w as usize, h as usize, r);
    }
    let mut out = Pixmap::new(w, h)?;
    for (px, a) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&alpha) {
        // Premultiplied black at reduced opacity.
        *px = [0, 0, 0, (a * SHADOW_ALPHA * 255.0).round() as u8];
    }
    out.draw_pixmap(
        pad as i32,
        pad as i32,
        pix.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    Some((out, Pt::new(origin.x - pad as f32, origin.y - pad as f32)))
}

/// One separable box-blur pass (three passes approximate a Gaussian).
fn box_blur(v: &mut [f32], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0f32; v.len()];
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &v[y * w..(y + 1) * w];
        let mut acc: f32 = (0..=r).map(|i| row[i.min(w - 1)]).sum::<f32>() + row[0] * r as f32;
        for x in 0..w {
            tmp[y * w + x] = acc * norm;
            acc += row[(x + r + 1).min(w - 1)] - row[x.saturating_sub(r)];
        }
    }
    for x in 0..w {
        let col = |y: usize| tmp[y.min(h - 1) * w + x];
        let mut acc: f32 = (0..=r).map(col).sum::<f32>() + col(0) * r as f32;
        for y in 0..h {
            v[y * w + x] = acc * norm;
            acc += col(y + r + 1) - col(y.saturating_sub(r));
        }
    }
}

/// Premultiplied RGBA pixmap → straight BGRA sprite.
fn to_sprite(pix: &Pixmap, origin: Pt) -> Sprite {
    let mut bgra = Vec::with_capacity(pix.data().len());
    for p in pix.data().as_chunks::<4>().0 {
        let a = p[3];
        let un =
            |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32) as u8 };
        bgra.extend([un(p[2]), un(p[1]), un(p[0]), a]);
    }
    Sprite {
        x: origin.x as i32,
        y: origin.y as i32,
        width: pix.width(),
        height: pix.height(),
        bgra,
    }
}

/// Mosaic (block average) followed by a soft blur: unreadable, and not reversible like a
/// light Gaussian blur can be.
fn blur(base: &Base, rect: Rect, scale: f32) -> Option<Sprite> {
    let bounds = Rect::from_size(base.width as f32, base.height as f32);
    let p = rect.to_pixels(&bounds);
    if p.width == 0 || p.height == 0 {
        return None;
    }
    let block = (12.0 * scale).round().max(6.0) as u32;
    let (w, h) = (p.width, p.height);
    let mut out = vec![0u8; (w * h * 4) as usize];
    let stride = base.width as usize * 4;
    for by in (0..h).step_by(block as usize) {
        for bx in (0..w).step_by(block as usize) {
            let (bw, bh) = (block.min(w - bx), block.min(h - by));
            let mut sum = [0u32; 3];
            for y in 0..bh {
                let row = (p.y + by + y) as usize * stride;
                for x in 0..bw {
                    let i = row + (p.x + bx + x) as usize * 4;
                    for c in 0..3 {
                        sum[c] += base.bgra[i + c] as u32;
                    }
                }
            }
            let n = bw * bh;
            let avg = sum.map(|s| (s / n) as u8);
            for y in 0..bh {
                for x in 0..bw {
                    let i = (((by + y) * w + bx + x) * 4) as usize;
                    out[i..i + 4].copy_from_slice(&[avg[0], avg[1], avg[2], 255]);
                }
            }
        }
    }
    // Soften the block edges per channel.
    let r = (block / 2).max(1) as usize;
    for c in 0..3 {
        let mut ch: Vec<f32> = out.as_chunks::<4>().0.iter().map(|p| p[c] as f32).collect();
        box_blur(&mut ch, w as usize, h as usize, r);
        for (px, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(ch) {
            px[c] = v.round() as u8;
        }
    }
    Some(Sprite { x: p.x as i32, y: p.y as i32, width: w, height: h, bgra: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(mark: Mark) -> Shape {
        Shape { id: 1, mark, rgb: 0xFF0000, stroke: 4.0, shadow: false, auto: false }
    }

    fn alpha_at(s: &Sprite, x: i32, y: i32) -> u8 {
        let (lx, ly) = ((x - s.x) as u32, (y - s.y) as u32);
        s.bgra[((ly * s.width + lx) * 4 + 3) as usize]
    }

    #[test]
    fn rect_outline_is_hollow_and_red() {
        let base = Base { bgra: &[], width: 0, height: 0 };
        let s = rasterize(
            &shape(Mark::Rect { rect: Rect::new(10.0, 10.0, 50.0, 40.0), fill: 0.0 }),
            &base,
            1.0,
        )
        .unwrap();
        assert_eq!(alpha_at(&s, 30, 25), 0, "inside is empty");
        assert_eq!(alpha_at(&s, 10, 25), 255, "edge is drawn");
        let i = (((25 - s.y) as u32 * s.width + (10 - s.x) as u32) * 4) as usize;
        assert_eq!(&s.bgra[i..i + 3], &[0, 0, 255], "BGRA red");
    }

    #[test]
    fn fill_is_translucent_and_shadow_grows_sprite() {
        let base = Base { bgra: &[], width: 0, height: 0 };
        let mut sh = shape(Mark::Ellipse { rect: Rect::new(0.0, 0.0, 40.0, 40.0), fill: 0.5 });
        let plain = rasterize(&sh, &base, 1.0).unwrap();
        let a = alpha_at(&plain, 20, 20);
        assert!((120..=135).contains(&a), "{a}");
        sh.shadow = true;
        let shadowed = rasterize(&sh, &base, 1.0).unwrap();
        assert!(shadowed.width > plain.width && shadowed.height > plain.height);
    }

    #[test]
    fn arrow_has_a_head() {
        let base = Base { bgra: &[], width: 0, height: 0 };
        let s = rasterize(
            &shape(Mark::Line { from: Pt::new(0.0, 50.0), to: Pt::new(100.0, 50.0), arrow: true }),
            &base,
            1.0,
        )
        .unwrap();
        // The 16px head (base at x=84, ±7px) is wider than the 4px shaft.
        assert!(alpha_at(&s, 86, 55) > 0);
        assert_eq!(alpha_at(&s, 30, 55), 0);
    }

    /// Text and colour emoji go through DirectWrite; only testable on Windows.
    #[cfg(windows)]
    #[test]
    fn text_and_colour_stickers_render() {
        let base = Base { bgra: &[], width: 0, height: 0 };
        let text = shape(Mark::Text { at: Pt::new(10.0, 10.0), text: "Hi".into(), size: 24.0 });
        let s = rasterize(&text, &base, 1.0).expect("text renders");
        assert!(s.bgra.as_chunks::<4>().0.iter().any(|p| p[3] > 200 && p[2] > 200 && p[1] < 60));

        let sticker =
            shape(Mark::Sticker { center: Pt::new(50.0, 50.0), emoji: "👍", size: 48.0 });
        let s = rasterize(&sticker, &base, 1.0).expect("sticker renders");
        // The thumbs-up is yellow regardless of the drawing colour (red): colour glyphs work.
        let yellow = s
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 200 && p[2] > 180 && p[1] > 140 && p[0] < 120);
        assert!(yellow.count() > 50, "expected colour emoji pixels");
    }

    #[test]
    fn blur_averages_blocks() {
        // Left half black, right half white.
        let (w, h) = (24u32, 12u32);
        let mut px = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let v = if x < 12 { 0 } else { 255 };
                px.extend([v, v, v, 255]);
            }
        }
        let base = Base { bgra: &px, width: w, height: h };
        let s = rasterize(&shape(Mark::Blur { rect: Rect::new(0.0, 0.0, 24.0, 12.0) }), &base, 1.0)
            .unwrap();
        let mid = ((6 * w + 12) * 4) as usize;
        assert!(s.bgra[mid] > 30 && s.bgra[mid] < 225, "edge softened: {}", s.bgra[mid]);
        assert_eq!(s.bgra[mid + 3], 255);
    }
}
