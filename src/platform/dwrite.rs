//! Text and colour-emoji rasterization with DirectWrite + Direct2D (software WIC target).
//!
//! Used once per committed text/sticker shape, so factories are created per call rather than
//! cached: it keeps the code free of global COM state at a cost of well under a millisecond.

use windows::{
    Win32::{
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT},
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED,
                D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
                D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
            },
            DirectWrite::{
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS, DWriteCreateFactory,
                IDWriteFactory,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
                WICBitmapCacheOnLoad,
            },
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        },
    },
    core::{HSTRING, w},
};

/// Renders `text` (may contain newlines) in `font` at `size` pixels in colour `rgb`.
/// Returns `(width, height, premultiplied BGRA)`, or `None` if DirectWrite fails.
pub fn render_text(text: &str, font: &str, size: f32, rgb: u32) -> Option<(u32, u32, Vec<u8>)> {
    match render(text, font, size, rgb) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("Snappingshot: text rendering failed: {e}");
            None
        }
    }
}

fn render(
    text: &str,
    font: &str,
    size: f32,
    rgb: u32,
) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    const PAD: f32 = 2.0;
    let color = |v: u32| ((v & 0xFF) as f32) / 255.0;
    // SAFETY: plain COM calls with valid arguments; every out-pointer refers to a live local,
    // and all interfaces are reference-counted wrappers released on drop.
    unsafe {
        // Already-initialized threads report S_FALSE / RPC_E_CHANGED_MODE; both are fine, the
        // calls below work in either apartment.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let format = dw.CreateTextFormat(
            &HSTRING::from(font),
            None,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size.max(1.0),
            w!("en-us"),
        )?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = dw.CreateTextLayout(&wide, &format, 100_000.0, 100_000.0)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut m)?;
        let width = (m.widthIncludingTrailingWhitespace + PAD * 2.0).ceil().max(1.0) as u32;
        let height = (m.height + PAD * 2.0).ceil().max(1.0) as u32;

        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap =
            wic.CreateBitmap(width, height, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
        // ClearType needs an opaque background; we render onto transparency.
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = target.CreateSolidColorBrush(
            &D2D1_COLOR_F { r: color(rgb >> 16), g: color(rgb >> 8), b: color(rgb), a: 1.0 },
            None,
        )?;
        target.BeginDraw();
        target.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        target.DrawTextLayout(
            windows_numerics::Vector2 { X: PAD, Y: PAD },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        target.EndDraw(None, None)?;

        let mut pixels = vec![0u8; (width * height * 4) as usize];
        bitmap.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        Ok((width, height, pixels))
    }
}
