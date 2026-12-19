//! "Pin on top": the finished snip in a small, borderless, always-on-top window.
//!
//! Drag to move, double-click / right-click / Esc to close, Ctrl+C to copy again. The
//! process exits when the pin closes, so nothing lingers.

use std::sync::Arc;

use gpui::{
    App, Bounds, Context, Corners, FocusHandle, KeyBinding, MouseButton, Render, RenderImage,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, actions, canvas,
    div, point, prelude::*, px, size,
};

use crate::export::{self, Rgba};

actions!(pin, [ClosePin, CopyPin]);

const KEY_CONTEXT: &str = "Pin";
/// Largest share of the screen a pin may cover initially.
const MAX_FRACTION: f32 = 0.6;

pub fn open(cx: &mut App, img: Rgba, scale: f32) {
    cx.bind_keys([
        KeyBinding::new("escape", ClosePin, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-c", CopyPin, Some(KEY_CONTEXT)),
    ]);
    let Some(display) = cx.primary_display() else {
        cx.quit();
        return;
    };
    let screen = display.bounds();
    let (w, h) = (img.width as f32 / scale.max(0.1), img.height as f32 / scale.max(0.1));
    let fit = (screen.size.width.as_f32() * MAX_FRACTION / w)
        .min(screen.size.height.as_f32() * MAX_FRACTION / h)
        .min(1.0);
    let (w, h) = ((w * fit).max(24.0), (h * fit).max(24.0));
    let origin = point(
        screen.origin.x + (screen.size.width - px(w)) * 0.5,
        screen.origin.y + (screen.size.height - px(h)) * 0.5,
    );

    // GPUI images are BGRA; keep the RGBA original for copying.
    let mut bgra = img.pixels.clone();
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let Some(buffer) = image::RgbaImage::from_raw(img.width, img.height, bgra) else {
        cx.quit();
        return;
    };
    let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    let rgba = Arc::new(img);

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size(px(w), px(h))))),
        display_id: Some(display.id()),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: true,
        show: true,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        ..Default::default()
    };
    let opened = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| PinView { focus: cx.focus_handle(), image, rgba });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        if let Some(h) = crate::overlay::hwnd(window) {
            crate::platform::force_foreground(h);
        }
        view
    });
    crate::overlay::quit_if_not_opened(opened, "pinned snip", cx);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.activate(true);
}

struct PinView {
    focus: FocusHandle,
    image: Arc<RenderImage>,
    rgba: Arc<Rgba>,
}

impl PinView {
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window.drop_image(self.image.clone());
        window.remove_window();
        cx.quit();
    }
}

impl Render for PinView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let image = self.image.clone();
        div()
            .id("pin")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .on_action(cx.listener(|this, _: &ClosePin, w, cx| this.close(w, cx)))
            .on_action(cx.listener(|this, _: &CopyPin, _, _| {
                if let Err(e) = export::copy_to_clipboard(&this.rgba) {
                    eprintln!("Snappingshot: {e:#}");
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, w, cx| {
                    if ev.click_count >= 2 {
                        this.close(w, cx);
                    } else {
                        w.start_window_move();
                    }
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, w, cx| this.close(w, cx)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        let _ =
                            window.paint_image(b, b, Corners::default(), image.clone(), 0, false);
                    },
                )
                .size_full(),
            )
    }
}
