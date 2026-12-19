//! Regenerates `assets/app.ico` and `assets/icon-256.png` from the SVG sources.
//!
//!     cargo run --example gen_icon
//!
//! Small sizes use the simplified glyph so they stay legible.

use std::{fs::File, io::BufWriter, path::Path};

use image::codecs::ico::{IcoEncoder, IcoFrame};

const SIZES: &[u32] = &[16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
const SMALL_MAX: u32 = 24;

fn render(svg: &[u8], size: u32) -> anyhow::Result<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).expect("non-zero size");
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia stores premultiplied RGBA; ICO/PNG want straight alpha.
    let mut rgba = pixmap.take();
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(rgba)
}

fn main() -> anyhow::Result<()> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let full = std::fs::read(assets.join("icon.svg"))?;
    let small = std::fs::read(assets.join("icon-small.svg"))?;

    let mut frames = Vec::new();
    for &size in SIZES {
        let svg = if size <= SMALL_MAX { &small } else { &full };
        let rgba = render(svg, size)?;
        if size == 256 {
            image::save_buffer(
                assets.join("icon-256.png"),
                &rgba,
                size,
                size,
                image::ExtendedColorType::Rgba8,
            )?;
        }
        frames.push(IcoFrame::as_png(&rgba, size, size, image::ExtendedColorType::Rgba8)?);
    }
    let out = BufWriter::new(File::create(assets.join("app.ico"))?);
    IcoEncoder::new(out).encode_images(&frames)?;
    println!("wrote assets/app.ico ({} sizes) and assets/icon-256.png", frames.len());
    Ok(())
}
