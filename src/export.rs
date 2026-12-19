//! CPU compositing of the final image, plus delivery to the clipboard / disk.
//!
//! Runs on a background thread after the overlay window is gone. The layer order matches the
//! GPU preview exactly: screenshot → redactions (bars, blur) → spotlight dim → annotations →
//! freeform cut-out. Shapes arrive pre-rendered as [`Sprite`]s, the same pixels the preview
//! showed.

use std::{
    borrow::Cow,
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};

use crate::{
    geometry::{PixelRect, Pt, Rect, polygon_spans},
    mask::{complement, covered_spans},
    model::Composition,
    render::Sprite,
};

/// How much of the original brightness survives the spotlight dim (out of 255).
/// Keep in sync with `overlay::FOCUS_DIM_ALPHA` (≈ 1 - 140/255).
pub const DIM_KEEP: u16 = 115;

pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Renders `comp` over a BGRA source image (as captured / uploaded to the GPU).
/// `sprites[i]` is the rendering of `comp.shapes[i]` (`None` if it rendered to nothing).
pub fn compose(
    bgra: &[u8],
    width: u32,
    height: u32,
    comp: &Composition,
    sprites: &[Option<Arc<Sprite>>],
) -> Rgba {
    let bounds = Rect::from_size(width as f32, height as f32);
    let crop = comp.crop.to_pixels(&bounds);
    let mut out = crop_to_rgba(bgra, width, crop);
    let mut canvas = Canvas { crop, px: &mut out };

    let layered = comp.shapes.iter().zip(sprites);
    for (_, sprite) in layered.clone().filter(|(s, _)| s.is_redaction()) {
        if let Some(sprite) = sprite {
            canvas.blend(sprite);
        }
    }

    let holes = comp.holes();
    if !holes.is_empty() {
        let mut covered = Vec::new();
        let mut gaps = Vec::new();
        let (x0, x1) = (crop.x as f32, (crop.x + crop.width) as f32);
        for row in 0..crop.height {
            let y = (crop.y + row) as f32 + 0.5;
            covered_spans(&holes, y, x0, x1, &mut covered);
            complement(&covered, x0, x1, &mut gaps);
            for &(a, b) in &gaps {
                canvas.dim_row(row, (a - x0).round() as u32, (b - x0).round() as u32);
            }
        }
    }

    for (_, sprite) in layered.filter(|(s, _)| !s.is_redaction()) {
        if let Some(sprite) = sprite {
            canvas.blend(sprite);
        }
    }

    if let Some(lasso) = &comp.lasso {
        canvas.cut_out(lasso);
    }

    Rgba { width: crop.width, height: crop.height, pixels: out }
}

fn crop_to_rgba(bgra: &[u8], src_width: u32, crop: PixelRect) -> Vec<u8> {
    let mut out = Vec::with_capacity(crop.width as usize * crop.height as usize * 4);
    let stride = src_width as usize * 4;
    for y in crop.y..crop.y + crop.height {
        let start = y as usize * stride + crop.x as usize * 4;
        let row = &bgra[start..start + crop.width as usize * 4];
        out.extend(row.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 0xFF]));
    }
    out
}

/// The output image (RGBA), positioned at `crop` within the screenshot.
struct Canvas<'a> {
    crop: PixelRect,
    px: &'a mut [u8],
}

impl Canvas<'_> {
    fn dim_row(&mut self, y: u32, x0: u32, x1: u32) {
        let w = self.crop.width;
        let (x0, x1) = (x0.min(w), x1.min(w));
        let start = (y * w + x0) as usize * 4;
        let end = (y * w + x1) as usize * 4;
        for p in self.px[start..end].as_chunks_mut::<4>().0 {
            for c in &mut p[..3] {
                *c = ((*c as u16 * DIM_KEEP + 127) / 255) as u8;
            }
        }
    }

    /// Straight-alpha "over" of a BGRA sprite, clipped to the crop.
    fn blend(&mut self, s: &Sprite) {
        let (cx, cy) = (self.crop.x as i64, self.crop.y as i64);
        let (cw, ch) = (self.crop.width as i64, self.crop.height as i64);
        let x0 = (s.x as i64 - cx).max(0);
        let y0 = (s.y as i64 - cy).max(0);
        let x1 = (s.x as i64 + s.width as i64 - cx).min(cw);
        let y1 = (s.y as i64 + s.height as i64 - cy).min(ch);
        for y in y0..y1 {
            let sy = (y + cy - s.y as i64) as usize;
            for x in x0..x1 {
                let sx = (x + cx - s.x as i64) as usize;
                let si = (sy * s.width as usize + sx) * 4;
                let a = s.bgra[si + 3] as u32;
                if a == 0 {
                    continue;
                }
                let di = ((y * cw + x) * 4) as usize;
                let src = [s.bgra[si + 2], s.bgra[si + 1], s.bgra[si]];
                for c in 0..3 {
                    let d = self.px[di + c] as u32;
                    self.px[di + c] = ((src[c] as u32 * a + d * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }

    /// Makes everything outside the freeform outline transparent.
    fn cut_out(&mut self, lasso: &[Pt]) {
        let w = self.crop.width;
        let mut spans = Vec::new();
        let mut keep = Vec::new();
        for row in 0..self.crop.height {
            let y = (self.crop.y + row) as f32 + 0.5;
            polygon_spans(lasso, y, &mut spans);
            keep.clear();
            keep.extend(
                spans.iter().map(|&(a, b)| (a - self.crop.x as f32, b - self.crop.x as f32)),
            );
            let mut gaps = Vec::new();
            complement(&keep, 0.0, w as f32, &mut gaps);
            for (a, b) in gaps {
                let (a, b) =
                    ((a.round().max(0.0) as u32).min(w), (b.round().max(0.0) as u32).min(w));
                for x in a..b {
                    let i = ((row * w + x) * 4) as usize;
                    self.px[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
                }
            }
        }
    }
}

// ---- delivery ----------------------------------------------------------------------------

pub fn copy_to_clipboard(img: &Rgba) -> Result<()> {
    let mut clipboard = arboard::Clipboard::new().context("opening the clipboard")?;
    clipboard
        .set_image(arboard::ImageData {
            width: img.width as usize,
            height: img.height as usize,
            bytes: Cow::Borrowed(&img.pixels),
        })
        .context("writing the image to the clipboard")
}

pub fn copy_text(text: &str) -> Result<()> {
    let mut clipboard = arboard::Clipboard::new().context("opening the clipboard")?;
    clipboard.set_text(text).context("writing text to the clipboard")
}

pub fn save_png(img: &Rgba, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    PngEncoder::new_with_quality(BufWriter::new(file), CompressionType::Fast, FilterType::Adaptive)
        .write_image(&img.pixels, img.width, img.height, ExtendedColorType::Rgba8)
        .with_context(|| format!("encoding {}", path.display()))
}

/// `<Pictures>/Screenshots`, unless a folder was chosen in the settings.
pub fn default_save_dir() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Screenshots")
}

/// `<dir>/snap-YYYYMMDD-HHMMSS.png`, with a suffix if that name is taken.
pub fn save_path_in(dir: &Path) -> PathBuf {
    let stamp = crate::platform::local_timestamp();
    let mut path = dir.join(format!("snap-{stamp}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("snap-{stamp}-{n}.png"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Mark, Shape};

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat((w * h) as usize)
    }

    fn pixel(img: &Rgba, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        img.pixels[i..i + 4].try_into().unwrap()
    }

    fn comp(crop: Rect, shapes: Vec<Shape>, focus: bool) -> Composition {
        Composition { crop, shapes, focus, lasso: None }
    }

    fn shape(mark: Mark) -> Shape {
        Shape { id: 1, mark, rgb: 0xFF0000, stroke: 0.0, shadow: false, auto: false }
    }

    fn sprite(x: i32, y: i32, w: u32, h: u32, bgra: [u8; 4]) -> Option<Arc<Sprite>> {
        Some(Arc::new(Sprite { x, y, width: w, height: h, bgra: bgra.repeat((w * h) as usize) }))
    }

    #[test]
    fn crops_and_converts_bgra_to_rgba() {
        let src = solid(10, 10, [1, 2, 3, 0]);
        let img = compose(&src, 10, 10, &comp(Rect::new(2.0, 3.0, 6.0, 5.0), vec![], true), &[]);
        assert_eq!((img.width, img.height), (4, 2));
        assert_eq!(pixel(&img, 0, 0), [3, 2, 1, 255]);
    }

    #[test]
    fn spotlight_dims_only_outside_highlights() {
        let src = solid(20, 20, [200, 200, 200, 255]);
        let hl = shape(Mark::Rect { rect: Rect::new(5.0, 5.0, 15.0, 15.0), fill: 0.0 });
        let img =
            compose(&src, 20, 20, &comp(Rect::from_size(20.0, 20.0), vec![hl], true), &[None]);
        assert_eq!(pixel(&img, 10, 10), [200, 200, 200, 255]);
        let dimmed = ((200 * DIM_KEEP + 127) / 255) as u8;
        assert_eq!(pixel(&img, 1, 1), [dimmed, dimmed, dimmed, 255]);
    }

    #[test]
    fn redactions_are_dimmed_but_annotations_are_not() {
        let src = solid(20, 20, [200, 200, 200, 255]);
        let hl = shape(Mark::Rect { rect: Rect::new(15.0, 15.0, 19.0, 19.0), fill: 0.0 });
        let bar = shape(Mark::Bar { rect: Rect::new(0.0, 0.0, 4.0, 4.0) });
        let pen = shape(Mark::Pen { points: vec![], highlighter: false });
        let sprites = [
            None,
            sprite(0, 0, 4, 4, [255, 255, 255, 255]),
            sprite(6, 0, 4, 4, [255, 255, 255, 255]),
        ];
        let c = comp(Rect::from_size(20.0, 20.0), vec![hl, bar, pen], true);
        let img = compose(&src, 20, 20, &c, &sprites);
        let dimmed = ((255 * DIM_KEEP + 127) / 255) as u8;
        assert_eq!(pixel(&img, 1, 1)[0], dimmed, "bar is under the dim");
        assert_eq!(pixel(&img, 7, 1), [255, 255, 255, 255], "pen is over the dim");
    }

    #[test]
    fn sprites_blend_with_straight_alpha_and_are_translated_into_the_crop() {
        let src = solid(20, 20, [0, 0, 0, 255]);
        let half_red = sprite(10, 10, 2, 2, [0, 0, 255, 128]); // BGRA
        let c = comp(
            Rect::new(10.0, 10.0, 20.0, 20.0),
            vec![shape(Mark::Rect { rect: Rect::default(), fill: 0.0 })],
            false,
        );
        let img = compose(&src, 20, 20, &c, &[half_red]);
        assert_eq!(pixel(&img, 0, 0), [128, 0, 0, 255]);
        assert_eq!(pixel(&img, 3, 3), [0, 0, 0, 255]);
    }

    #[test]
    fn freeform_cut_out_is_transparent_outside() {
        let src = solid(10, 10, [9, 9, 9, 255]);
        let mut c = comp(Rect::from_size(10.0, 10.0), vec![], false);
        c.lasso = Some(vec![Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(0.0, 10.0)]);
        let img = compose(&src, 10, 10, &c, &[]);
        assert_eq!(pixel(&img, 1, 1)[3], 255);
        assert_eq!(pixel(&img, 9, 9)[3], 0);
    }
}
