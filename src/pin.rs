//! "Pin on top": the finished snip in a small, borderless, always-on-top window.
//!
//! Drag to move, double-click / right-click / Esc / q to close, Ctrl+C to copy again,
//! Ctrl+S to save PNG. The process exits when the pin closes, so nothing lingers.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Corners, DisplayId, FocusHandle, KeyBinding, MouseButton, Render,
    RenderImage, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    actions, canvas, div, point, prelude::*, px, size,
};

use crate::export::{self, Rgba};
use crate::overlay::hsla;
use crate::theme::Settings;

actions!(pin, [ClosePin, CopyPin, SavePin]);

const KEY_CONTEXT: &str = "Pin";
/// Largest share of the screen a pin may cover initially.
const MAX_FRACTION: f32 = 0.6;

pub fn open(cx: &mut App, img: Rgba, scale: f32, display_id: Option<DisplayId>) {
    cx.bind_keys([
        KeyBinding::new("escape", ClosePin, Some(KEY_CONTEXT)),
        KeyBinding::new("q", ClosePin, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-c", CopyPin, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-s", SavePin, Some(KEY_CONTEXT)),
    ]);
    let display = display_id
        .and_then(|id| cx.displays().into_iter().find(|d| d.id() == id))
        .or_else(|| cx.primary_display());
    let Some(display) = display else {
        cx.quit();
        return;
    };
    let screen = display.visible_bounds();
    let (w, h) = (img.width as f32 / scale.max(0.1), img.height as f32 / scale.max(0.1));
    let fit = ((screen.size.width.as_f32() - 32.0).max(80.0) * MAX_FRACTION / w)
        .min((screen.size.height.as_f32() - 32.0).max(80.0) * MAX_FRACTION / h)
        .min(1.0);
    let (w, h) = ((w * fit).max(24.0), (h * fit).max(24.0));
    let origin = point(
        screen.origin.x + (screen.size.width - px(w)) * 0.5,
        screen.origin.y + (screen.size.height - px(h)) * 0.5,
    );

    let has_alpha = img.pixels.as_chunks::<4>().0.iter().any(|p| p[3] < 255);

    // GPUI images are BGRA; keep the RGBA original for copying/saving.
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
        window_background: if has_alpha {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    let opened = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| PinView {
            focus: cx.focus_handle(),
            image,
            rgba,
            has_alpha,
            toast: None,
            toast_gen: 0,
        });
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
    has_alpha: bool,
    toast: Option<String>,
    toast_gen: u64,
}

impl PinView {
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window.drop_image(self.image.clone());
        window.remove_window();
        cx.quit();
    }

    fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some(msg.into());
        self.toast_gen += 1;
        let current = self.toast_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1400)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_gen == current {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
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
            .relative()
            .when(!self.has_alpha, |d| d.border_1().border_color(hsla(0x888888, 0.55)))
            .on_action(cx.listener(|this, _: &ClosePin, w, cx| this.close(w, cx)))
            .on_action(cx.listener(|this, _: &CopyPin, _, cx| {
                match export::copy_to_clipboard(&this.rgba) {
                    Ok(()) => this.show_toast("Copied", cx),
                    Err(e) => {
                        eprintln!("Snappingshot: {e:#}");
                        this.show_toast("Copy failed", cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &SavePin, _, cx| {
                let dir = Settings::load().save_dir();
                let path = export::save_path_in(&dir);
                match export::save_png(&this.rgba, &path) {
                    Ok(()) => this.show_toast("Saved PNG", cx),
                    Err(e) => {
                        eprintln!("Snappingshot: {e:#}");
                        this.show_toast("Save failed", cx);
                    }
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
                    move |bounds, _, window, _| {
                        let _ = window.paint_image(
                            bounds,
                            bounds,
                            Corners::default(),
                            image.clone(),
                            0,
                            false,
                        );
                    },
                )
                .size_full(),
            )
            .when_some(self.toast.clone(), |el, msg| {
                el.child(
                    div().absolute().inset_0().flex().items_center().justify_center().child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded(px(6.))
                            .bg(hsla(0x09090B, 0.88))
                            .border_1()
                            .border_color(hsla(0xFFFFFF, 0.2))
                            .text_xs()
                            .text_color(hsla(0xFAFAFA, 1.0))
                            .child(msg),
                    ),
                )
            })
    }
}
