//! Text recognition with the OCR engine built into Windows (`Windows.Media.Ocr`).
//!
//! Runs offline with the user's installed language packs. Called on a background thread.

use anyhow::{Context as _, Result, bail};
use windows::{
    Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
};

use crate::{analyze::OcrWord, geometry::Rect};

/// Recognizes text in a BGRA image. Word rectangles are in the image's pixels.
pub fn recognize(bgra: &[u8], width: u32, height: u32) -> Result<Vec<Vec<OcrWord>>> {
    // SAFETY: plain COM call; an already-initialized thread just reports so.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .context("no OCR language is installed (Settings → Time & language → Language)")?;
    // The engine rejects images over a size limit; shrink by a whole factor if needed.
    let max = OcrEngine::MaxImageDimension().unwrap_or(2600).max(1);
    let factor = width.max(height).div_ceil(max).max(1);
    let (pixels, w, h) = if factor > 1 {
        downscale(bgra, width, height, factor)
    } else {
        (bgra.to_vec(), width, height)
    };
    if w < 40 || h < 40 {
        bail!("the selection is too small to read");
    }

    let writer = DataWriter::new()?;
    writer.WriteBytes(&pixels)?;
    let buffer = writer.DetachBuffer()?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
        BitmapAlphaMode::Ignore,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join().context("recognizing text")?;

    let f = factor as f32;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            words.push(OcrWord {
                text: word.Text()?.to_string_lossy(),
                rect: Rect::new(r.X * f, r.Y * f, (r.X + r.Width) * f, (r.Y + r.Height) * f),
            });
        }
        if !words.is_empty() {
            lines.push(words);
        }
    }
    Ok(lines)
}

fn downscale(bgra: &[u8], w: u32, h: u32, f: u32) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = (w / f, h / f);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            for dy in 0..f {
                for dx in 0..f {
                    let i = (((y * f + dy) * w + x * f + dx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += bgra[i + c] as u32;
                    }
                }
            }
            out.extend(sum.map(|s| (s / (f * f)) as u8));
        }
    }
    (out, nw, nh)
}
