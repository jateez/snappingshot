//! Grabbing the screen, before any window of ours exists.

use anyhow::{Context as _, Result};
use xcap::Monitor;

use crate::geometry::Rect;

/// A frozen frame of one monitor.
pub struct Capture {
    /// Pixel data in **BGRA** order (what `gpui::RenderImage` expects), opaque.
    pub bgra: image::RgbaImage,
    /// Monitor origin in physical (virtual-desktop) pixels.
    pub origin: (i32, i32),
    /// Monitor DPI scale (physical / logical).
    pub scale: f32,
    /// Visible windows on this monitor, in image pixels, topmost first (for window mode).
    pub windows: Vec<Rect>,
}

/// Captures the monitor under the mouse cursor (falling back to the primary monitor).
pub fn capture_active_monitor() -> Result<Capture> {
    let monitor = crate::platform::cursor_position()
        .and_then(|(x, y)| Monitor::from_point(x, y).ok())
        .map(Ok)
        .unwrap_or_else(primary_monitor)?;

    let origin = (monitor.x()?, monitor.y()?);
    let scale = monitor.scale_factor().unwrap_or(1.0);
    // Listed first, so the window stack matches the frame as closely as possible.
    let raw_windows = crate::platform::visible_windows();
    let mut img = monitor.capture_image().context("capturing the screen")?;
    rgba_to_bgra_opaque(&mut img);
    let screen = Rect::from_size(img.width() as f32, img.height() as f32);
    let windows = windows_on_screen(&raw_windows, origin, screen);
    crate::trace::mark(format_args!("{} windows on this monitor", windows.len()));
    Ok(Capture { bgra: img, origin, scale, windows })
}

/// Translates virtual-desktop window rects into image pixels, clipped to the monitor.
fn windows_on_screen(raw: &[(i32, i32, i32, i32)], origin: (i32, i32), screen: Rect) -> Vec<Rect> {
    let (ox, oy) = (origin.0 as f32, origin.1 as f32);
    raw.iter()
        .map(|&(l, t, r, b)| {
            Rect::new(l as f32 - ox, t as f32 - oy, r as f32 - ox, b as f32 - oy).intersect(&screen)
        })
        .filter(|r| r.width() >= 8.0 && r.height() >= 8.0)
        .collect()
}

fn primary_monitor() -> Result<Monitor> {
    let monitors = Monitor::all().context("listing monitors")?;
    let primary = monitors.iter().position(|m| m.is_primary().unwrap_or(false));
    monitors.into_iter().nth(primary.unwrap_or(0)).context("no monitor found")
}

/// In-place channel swizzle; no second full-screen buffer is allocated.
fn rgba_to_bgra_opaque(img: &mut image::RgbaImage) {
    for p in img.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 0xFF;
    }
}
