//! The full-screen capture overlay: a GPUI view over the frozen screenshot.
//!
//! Mouse is a complete interface (drag + toolbar + "More" panel); the keyboard is an optional
//! layer: conventional shortcuts are GPUI actions/keybindings, and vim motions go through
//! [`crate::vim`] for whatever keys no binding claimed.
//!
//! Committed shapes are rasterized once into sprites ([`crate::render`]) and drawn as images;
//! only the shape being drawn is previewed with GPU primitives. Sprite images are released
//! from the GPU atlas as soon as a shape leaves the canvas (undo, eraser) and when the overlay
//! closes, so memory stays bounded however long a session runs.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, Corners, CursorStyle, FocusHandle, FontWeight,
    Global, Hsla, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    PathBuilder, Pixels, Point, RenderImage, SharedString, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, actions, canvas, div, fill, point, prelude::*, px,
    quad, rgb,
};

use crate::{
    analyze,
    capture::Capture,
    export,
    geometry::{PixelRect, Pt, Rect},
    icons::{Icon, Tooltip, icon},
    mask,
    model::{Draft, Editor, FILLS, Mark, PALETTE, STICKERS, SnipMode, Tool},
    render::{self, Sprite},
    theme::{Settings, Theme},
    vim::{self, Command, Feed},
};

actions!(
    snappingshot,
    [
        Cancel,
        Confirm,
        NewLine,
        Copy,
        Save,
        Undo,
        Redo,
        DeleteLast,
        SelectAll,
        ToggleHelp,
        Pin,
        EditInPaint,
        Share,
        ToggleAutoRedact
    ]
);

const KEY_CONTEXT: &str = "Overlay";
const KEY_CONTEXT_TEXT: &str = "OverlayText";
const KEY_CONTEXT_PANEL: &str = "OverlayPanel";

/// Black overlay outside the selection (UI only, never exported).
const UI_DIM_ALPHA: f32 = 0.6;
/// Spotlight dim inside the canvas (exported). Keep in sync with `export::DIM_KEEP`.
const FOCUS_DIM_ALPHA: f32 = 1.0 - export::DIM_KEEP as f32 / 255.0;
/// Magnifier: source pixels per side and zoom factor.
const LOUPE_SPAN: u32 = 15;
const LOUPE_ZOOM: u32 = 8;

fn bind_keys(cx: &mut App) {
    let normal = Some(KEY_CONTEXT);
    let text = Some(KEY_CONTEXT_TEXT);
    let panel = Some(KEY_CONTEXT_PANEL);
    cx.bind_keys([
        // Normal canvas editing shortcuts.
        KeyBinding::new("escape", Cancel, normal),
        KeyBinding::new("enter", Confirm, normal),
        KeyBinding::new("ctrl-c", Copy, normal),
        KeyBinding::new("ctrl-s", Save, normal),
        KeyBinding::new("ctrl-z", Undo, normal),
        KeyBinding::new("ctrl-shift-z", Redo, normal),
        KeyBinding::new("ctrl-y", Redo, normal),
        KeyBinding::new("ctrl-a", SelectAll, normal),
        KeyBinding::new("backspace", DeleteLast, normal),
        KeyBinding::new("delete", DeleteLast, normal),
        KeyBinding::new("f1", ToggleHelp, normal),
        KeyBinding::new("ctrl-p", Pin, normal),
        KeyBinding::new("ctrl-e", EditInPaint, normal),
        KeyBinding::new("ctrl-shift-s", Share, normal),
        KeyBinding::new("ctrl-shift-d", ToggleAutoRedact, normal),
        // Text-typing mode: keep editing safe from accidental export/select-all/undo.
        KeyBinding::new("escape", Cancel, text),
        KeyBinding::new("enter", Confirm, text),
        KeyBinding::new("shift-enter", NewLine, text),
        KeyBinding::new("backspace", DeleteLast, text),
        // Modal panel open (Help / More / QR): trap keys so nothing mutates behind the panel.
        KeyBinding::new("escape", Cancel, panel),
        KeyBinding::new("f1", ToggleHelp, panel),
    ]);
}

/// Present while work continues after the overlay closes (export, pin, recording), so
/// closing the window doesn't quit the app early.
pub struct Exporting;
impl Global for Exporting {}

/// Opens the overlay on the display that was captured, in `mode` or else the last one used.
pub fn open(cx: &mut App, capture: Capture, mode: Option<SnipMode>) {
    bind_keys(cx);
    cx.on_window_closed(|_, _| crate::trace::mark("window closed")).detach();

    let (mx, my) = (capture.origin.0 as f32, capture.origin.1 as f32);
    let s = capture.scale;
    let display = cx
        .displays()
        .into_iter()
        .find(|d| {
            let o = d.bounds().origin;
            (o.x.as_f32() * s - mx).abs() < 2.0 && (o.y.as_f32() * s - my).abs() < 2.0
        })
        .or_else(|| cx.primary_display());
    let Some(display) = display else {
        eprintln!("Snappingshot: no display found");
        cx.quit();
        return;
    };

    let display_id = display.id();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(display.bounds())),
        display_id: Some(display_id),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: true,
        show: true,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        ..Default::default()
    };
    crate::trace::mark("opening window");
    let opened = cx.open_window(options, move |window, cx| {
        crate::trace::mark("window created");
        let view = cx.new(|cx| Overlay::new(capture, mode, Some(display_id), cx));
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        if let Some(h) = hwnd(window) {
            crate::platform::force_foreground(h);
        }
        view
    });
    quit_if_not_opened(opened, "capture overlay", cx);

    cx.on_window_closed(|cx, _| {
        if !cx.has_global::<Exporting>() {
            cx.quit();
        }
    })
    .detach();
    cx.activate(true);
}

/// Window creation is asynchronous. The app quits explicitly, so a window that fails to
/// open would otherwise leave a process running with nothing on screen.
pub(crate) fn quit_if_not_opened<V: 'static>(
    opened: gpui::Task<anyhow::Result<gpui::WindowHandle<V>>>,
    what: &'static str,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        if let Err(e) = opened.await {
            eprintln!("Snappingshot: couldn't open the {what}: {e:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// What happens to the finished image (it is always copied to the clipboard too).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Clipboard,
    File,
    Pin,
    Paint,
    Share,
}

#[derive(Clone, Debug, PartialEq)]
enum Panel {
    None,
    Help,
    More,
    Qr(Vec<String>),
}

/// What to do with recognized text.
#[derive(Clone, Copy)]
enum OcrUse {
    CopyText,
    /// `auto`: started by the auto-redact setting, so it stays quiet when nothing is found.
    Redact {
        auto: bool,
    },
}

/// A rendered shape uploaded as an image.
#[derive(Clone)]
struct SpriteEntry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    image: Arc<RenderImage>,
}

impl SpriteEntry {
    fn new(s: Sprite) -> Option<Self> {
        let buffer = image::RgbaImage::from_raw(s.width, s.height, s.bgra)?;
        Some(Self {
            x: s.x,
            y: s.y,
            width: s.width,
            height: s.height,
            image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
        })
    }

    fn rect(&self) -> Rect {
        let (x, y) = (self.x as f32, self.y as f32);
        Rect::new(x, y, x + self.width as f32, y + self.height as f32)
    }

    /// A pixel copy for the export thread.
    fn to_sprite(&self) -> Option<Sprite> {
        Some(Sprite {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            bgra: self.image.as_bytes(0)?.to_vec(),
        })
    }
}

pub struct Overlay {
    focus: FocusHandle,
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    /// Monitor origin (physical px) and DPI scale of the capture.
    origin: (i32, i32),
    scale: f32,
    display_id: Option<gpui::DisplayId>,
    editor: Editor,
    vim: vim::Vim,
    panel: Panel,
    finishing: bool,
    /// Whether Win+Shift+S is routed to us (read once; updated when toggled).
    default_shortcut: bool,
    shortcut_error: Option<SharedString>,
    settings: Settings,
    /// Rendered shapes by id (`None`: rendered to nothing). Kept for shapes on the canvas and
    /// those redo can bring back.
    sprites: HashMap<u64, Option<SpriteEntry>>,
    /// Shape ids painted last frame, to release images of shapes that went away.
    drawn: HashSet<u64>,
    erasing: bool,
    loupe_on: bool,
    /// The magnifier image and the pixel it was made for.
    loupe: Option<((u32, u32), Arc<RenderImage>)>,
    /// Images to release from the GPU at the next frame.
    stale: Vec<Arc<RenderImage>>,
    toast: Option<SharedString>,
    toast_gen: u64,
    /// OCR/QR work in flight.
    busy: bool,
    /// Bumped whenever the selection changes so stale async auto-redactions are ignored.
    selection_gen: u64,
    /// The area auto-redact last ran for.
    auto_redacted_for: Option<Rect>,
    /// The selection the toolbar is placed against; updated only when the selection settles.
    toolbar_anchor: Option<Rect>,
    /// Render count, for `SNAPPINGSHOT_TRACE`.
    renders: u64,
}

impl Overlay {
    fn new(
        capture: Capture,
        mode: Option<SnipMode>,
        display_id: Option<gpui::DisplayId>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (width, height) = capture.bgra.dimensions();
        // Moves the pixels; the only full-size copy lives in the RenderImage (and on the GPU).
        let image = Arc::new(RenderImage::new([image::Frame::new(capture.bgra)]));
        let settings = Settings::load();
        let mut editor =
            Editor::new(width as f32, height as f32, capture.scale).with_windows(capture.windows);
        editor.set_mode(mode.unwrap_or(settings.mode));
        if let Some((x, y)) = crate::platform::cursor_position() {
            // Start the window-mode preview under the pointer, before it first moves.
            let (ox, oy) = capture.origin;
            editor.cursor = editor.bounds.clamp_point(Pt::new((x - ox) as f32, (y - oy) as f32));
        }
        Self {
            focus: cx.focus_handle(),
            image,
            width,
            height,
            origin: capture.origin,
            scale: capture.scale,
            display_id,
            editor,
            vim: vim::Vim::default(),
            panel: Panel::None,
            finishing: false,
            default_shortcut: crate::platform::is_default_shortcut(),
            shortcut_error: None,
            settings,
            sprites: HashMap::new(),
            drawn: HashSet::new(),
            erasing: false,
            loupe_on: false,
            loupe: None,
            stale: Vec::new(),
            toast: None,
            toast_gen: 0,
            busy: false,
            selection_gen: 0,
            auto_redacted_for: None,
            toolbar_anchor: None,
            renders: 0,
        }
    }

    fn base(&self) -> &[u8] {
        self.image.as_bytes(0).unwrap_or(&[])
    }

    fn update_settings(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        f(&mut self.settings);
        if let Err(e) = self.settings.save() {
            eprintln!("Snappingshot: failed to save settings: {e:#}");
        }
        cx.notify();
    }

    /// Switches capture mode and remembers it for next time.
    fn set_mode(&mut self, mode: SnipMode, cx: &mut Context<Self>) {
        self.editor.set_mode(mode);
        self.selection_gen += 1;
        self.update_settings(|s| s.mode = mode, cx);
        self.toast(format!("Mode: {}", mode.label()), cx);
    }

    fn toggle_default_shortcut(&mut self, cx: &mut Context<Self>) {
        let enable = !self.default_shortcut;
        match crate::platform::set_default_shortcut(enable) {
            Ok(()) => {
                self.default_shortcut = enable;
                self.shortcut_error = None;
            }
            Err(e) => self.shortcut_error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    fn toast(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(msg.into());
        self.toast_gen += 1;
        let generation = self.toast_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2600)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_gen == generation {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Image pixels per logical pixel for the current window.
    fn k(&self, window: &Window) -> f32 {
        let w = window.viewport_size().width.as_f32();
        if w > 0.0 { self.width as f32 / w } else { 1.0 }
    }

    fn to_image(&self, p: Point<Pixels>, window: &Window) -> Pt {
        let k = self.k(window);
        Pt::new(p.x.as_f32() * k, p.y.as_f32() * k)
    }

    fn canvas_px(&self) -> PixelRect {
        self.editor.canvas().to_pixels(&self.editor.bounds)
    }

    // ---- sprites ---------------------------------------------------------------------------

    /// Renders new shapes and releases images of shapes that left the canvas.
    fn sync_sprites(&mut self, window: &mut Window) {
        let base = render::Base {
            bgra: self.image.as_bytes(0).unwrap_or(&[]),
            width: self.width,
            height: self.height,
        };
        for s in &self.editor.shapes {
            self.sprites.entry(s.id).or_insert_with(|| {
                render::rasterize(s, &base, self.scale).and_then(SpriteEntry::new)
            });
        }
        let live: HashSet<u64> = self.editor.shapes.iter().map(|s| s.id).collect();
        for id in self.drawn.difference(&live) {
            if let Some(Some(e)) = self.sprites.get(id) {
                let _ = window.drop_image(e.image.clone());
            }
        }
        let redo: HashSet<u64> = self.editor.redo_ids().collect();
        self.sprites.retain(|id, _| live.contains(id) || redo.contains(id));
        self.drawn = live;
        for img in self.stale.drain(..) {
            let _ = window.drop_image(img);
        }
    }

    fn sprite(&self, id: u64) -> Option<&SpriteEntry> {
        self.sprites.get(&id).and_then(Option::as_ref)
    }

    /// Updates the magnifier image when the pointer moved to another pixel.
    fn sync_loupe(&mut self) {
        let visible = self.loupe_on || self.editor.tool == Tool::Picker;
        if !visible {
            if let Some((_, img)) = self.loupe.take() {
                self.stale.push(img);
            }
            return;
        }
        let c = self.editor.cursor;
        let at = (
            (c.x as u32).min(self.width.saturating_sub(1)),
            (c.y as u32).min(self.height.saturating_sub(1)),
        );
        if self.loupe.as_ref().is_some_and(|(p, _)| *p == at) {
            return;
        }
        let side = LOUPE_SPAN * LOUPE_ZOOM;
        let mut out = vec![0u8; (side * side * 4) as usize];
        let base = self.base();
        let half = (LOUPE_SPAN / 2) as i64;
        for y in 0..side {
            let sy = at.1 as i64 + (y / LOUPE_ZOOM) as i64 - half;
            for x in 0..side {
                let sx = at.0 as i64 + (x / LOUPE_ZOOM) as i64 - half;
                let i = ((y * side + x) * 4) as usize;
                if sx >= 0 && sy >= 0 && (sx as u32) < self.width && (sy as u32) < self.height {
                    let si = ((sy as u32 * self.width + sx as u32) * 4) as usize;
                    out[i..i + 4].copy_from_slice(&[base[si], base[si + 1], base[si + 2], 255]);
                } else {
                    out[i..i + 4].copy_from_slice(&[40, 40, 40, 255]);
                }
            }
        }
        if let Some(buf) = image::RgbaImage::from_raw(side, side, out) {
            let img = Arc::new(RenderImage::new([image::Frame::new(buf)]));
            if let Some((_, old)) = self.loupe.replace((at, img)) {
                self.stale.push(old);
            }
        }
    }

    // ---- mouse -----------------------------------------------------------------------------

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.reset();
        self.editor.keyboard_active = false;
        let p = self.to_image(ev.position, window);
        if self.panel != Panel::None {
            self.panel = Panel::None;
            cx.notify();
            return;
        }
        if self.editor.text.is_some() {
            self.editor.commit_text();
            if self.editor.tool != Tool::Text {
                cx.notify();
                return;
            }
        }
        match self.editor.tool {
            Tool::Text => self.editor.start_text(p),
            Tool::Picker => self.pick_color(p, cx),
            Tool::Eraser => {
                self.erasing = true;
                self.erase_at(p);
            }
            tool => {
                if let Some(h) = self.editor.handle_at(p) {
                    self.editor.resizing = Some(h);
                } else {
                    self.editor.begin(p);
                    if tool == Tool::Sticker {
                        self.editor.commit();
                    }
                }
            }
        }
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.to_image(ev.position, window);
        if ev.dragging() {
            if let Some(h) = self.editor.resizing {
                self.editor.drag_handle(h, p);
                self.selection_gen += 1;
                cx.notify();
                return;
            }
            if self.erasing {
                self.editor.cursor = p;
                if self.erase_at(p) {
                    cx.notify();
                }
                return;
            }
            if self.editor.draft.is_some() {
                self.editor.drag_to(p, ev.modifiers.shift);
                cx.notify();
                return;
            }
        } else if self.editor.resizing.is_some() || self.erasing {
            // Mouse was released outside the window (e.g. another monitor): finish cleanly.
            if self.editor.resizing.is_some() {
                self.editor.end_handle_drag();
            }
            self.erasing = false;
            cx.notify();
        }
        let hovered = self.editor.window_preview();
        self.editor.cursor = self.editor.bounds.clamp_point(p);
        let keyboard_was_active = std::mem::take(&mut self.editor.keyboard_active);
        // Redraw only when something visible changed, not on every pixel of movement.
        if keyboard_was_active || self.editor.window_preview() != hovered || self.follows_pointer()
        {
            cx.notify();
        }
    }

    fn mouse_up(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.editor.resizing.is_some() {
            self.editor.end_handle_drag();
        }
        self.erasing = false;
        if self.editor.draft.is_some() {
            self.editor.commit();
        }
        cx.notify();
    }

    /// Whether something is drawn at the pointer (loupe, sticker preview).
    fn follows_pointer(&self) -> bool {
        self.loupe_on || matches!(self.editor.tool, Tool::Picker | Tool::Sticker)
    }

    fn pick_color(&mut self, p: Pt, cx: &mut Context<Self>) {
        let p = self.editor.bounds.clamp_point(p);
        let (x, y) = ((p.x as u32).min(self.width - 1), (p.y as u32).min(self.height - 1));
        let rgb = analyze::pixel_rgb(self.base(), self.width, x, y);
        self.editor.set_color(rgb);
        let hex = format!("#{rgb:06X}");
        let msg = match export::copy_text(&hex) {
            Ok(()) => format!("{hex} copied · now drawing in it"),
            Err(_) => format!("{hex} · now drawing in it"),
        };
        self.toast(msg, cx);
    }

    /// Removes the topmost shape under `p`. Returns whether one was removed.
    fn erase_at(&mut self, p: Pt) -> bool {
        let tol = 4.0 * self.scale;
        let hit = self.editor.shapes.iter().rev().find(|s| {
            let extent = self.sprite(s.id).map(SpriteEntry::rect).unwrap_or_default();
            s.hit(p, extent, tol)
        });
        match hit.map(|s| s.id) {
            Some(id) => self.editor.remove(&[id]),
            None => false,
        }
    }

    // ---- actions ---------------------------------------------------------------------------

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::None {
            self.panel = Panel::None;
        } else if self.editor.discard_text() {
        } else if self.vim.pending_display().is_some() {
            self.vim.reset();
        } else if self.editor.cancel_draft() {
        } else {
            self.close(window, cx);
            return;
        }
        cx.notify();
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::None {
            return;
        }
        if self.editor.text.is_some() {
            self.editor.commit_text();
            cx.notify();
        } else if self.editor.draft.is_some() {
            self.editor.commit();
            cx.notify();
        } else {
            self.finish(Delivery::Clipboard, window, cx);
        }
    }

    fn delete_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::None {
            return;
        }
        if self.editor.text.is_some() {
            self.editor.backspace_text();
            cx.notify();
        } else {
            self.run(Command::DeleteLast, 1, window, cx);
        }
    }

    fn run(&mut self, cmd: Command, count: u32, window: &mut Window, cx: &mut Context<Self>) {
        let e = &mut self.editor;
        match cmd {
            Command::Move { motion, fast } => e.apply_motion(motion, fast, count),
            Command::Anchor => match e.tool {
                Tool::Eraser => {
                    let c = e.cursor;
                    self.erase_at(c);
                }
                Tool::Picker => {
                    let c = e.cursor;
                    return self.pick_color(c, cx);
                }
                _ => e.anchor(),
            },
            Command::SwapAnchor => e.swap_anchor(),
            Command::Tool(t) => e.set_tool(t),
            Command::CycleColor => e.cycle_color(),
            Command::ToggleFocus => {
                e.focus = !e.focus;
                let msg = if e.focus {
                    if e.shapes.iter().any(|s| s.hole().is_some()) {
                        "Spotlight on"
                    } else {
                        "Spotlight on · draw a box or circle to highlight"
                    }
                } else {
                    "Spotlight off"
                };
                return self.toast(msg, cx);
            }
            Command::Stroke(d) => e.adjust_stroke(d as f32 * count as f32),
            Command::DeleteLast => {
                e.delete_last(count as usize);
            }
            Command::Undo => {
                for _ in 0..count {
                    e.undo();
                }
            }
            Command::Redo => {
                for _ in 0..count {
                    e.redo();
                }
            }
            Command::CycleFill => {
                e.cycle_fill();
                let pct = (FILLS[e.fill] * 100.0) as u32;
                return self.toast(format!("Fill {pct}%"), cx);
            }
            Command::ToggleShadow => {
                e.shadow = !e.shadow;
                let on = if e.shadow { "on" } else { "off" };
                return self.toast(format!("Shadow {on}"), cx);
            }
            Command::ToggleLoupe => self.loupe_on = !self.loupe_on,
            Command::More => {
                e.commit_text();
                self.panel = if self.panel == Panel::More { Panel::None } else { Panel::More };
            }
            Command::Help => {
                e.commit_text();
                self.panel = if self.panel == Panel::Help { Panel::None } else { Panel::Help };
            }
            Command::CopyText => return self.ocr(OcrUse::CopyText, cx),
            Command::Redact => return self.redact(cx),
            Command::Qr => return self.read_qr(cx),
            Command::AutoCrop => return self.auto_crop(cx),
            Command::Record => return self.record(window, cx),
            Command::Delay(secs) => return self.relaunch_delayed(secs, window, cx),
            Command::Yank => return self.finish(Delivery::Clipboard, window, cx),
            Command::Quit => return self.close(window, cx),
            Command::CycleTheme => return self.update_settings(|s| s.cycle_theme(), cx),
            Command::CycleFont => return self.update_settings(|s| s.cycle_font(), cx),
            Command::CycleMode => {
                let next = e.mode.next();
                return self.set_mode(next, cx);
            }
        }
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        // Modal panels trap keyboard input so accidental keys never mutate or quit behind them.
        if self.panel != Panel::None {
            self.vim.reset();
            if !ks.modifiers.control && !ks.modifiers.alt {
                match ks.key_char.as_deref() {
                    Some("q") => {
                        self.panel = Panel::None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                    Some("?") => {
                        self.panel =
                            if self.panel == Panel::Help { Panel::None } else { Panel::Help };
                        cx.stop_propagation();
                        cx.notify();
                    }
                    Some("M") => {
                        self.panel =
                            if self.panel == Panel::More { Panel::None } else { Panel::More };
                        cx.stop_propagation();
                        cx.notify();
                    }
                    Some("t") if self.panel == Panel::Help => {
                        cx.stop_propagation();
                        self.update_settings(|s| s.cycle_theme(), cx);
                    }
                    Some("T") if self.panel == Panel::Help => {
                        cx.stop_propagation();
                        self.update_settings(|s| s.cycle_font(), cx);
                    }
                    _ => {}
                }
            }
            return;
        }
        // Typing into a text box takes every printable key (including AltGr on Windows)
        // and blocks Vim / navigation keys from leaking through.
        if self.editor.text.is_some() {
            let altgr = ks.modifiers.control && ks.modifiers.alt;
            let plain = !ks.modifiers.control && !ks.modifiers.alt;
            if (plain || altgr)
                && let Some(ch) = ks.key_char.as_deref()
                && ks.key != "tab"
                && !ch.chars().any(char::is_control)
            {
                self.editor.type_text(ch);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let key = vim::Key {
            key: &ks.key,
            ch: ks.key_char.as_deref(),
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
        };
        match self.vim.feed(key) {
            Feed::Command(cmd, count) => {
                cx.stop_propagation();
                self.run(cmd, count, window, cx);
            }
            Feed::Pending => {
                cx.stop_propagation();
                cx.notify();
            }
            Feed::Unhandled => {}
        }
    }

    // ---- selection tools -------------------------------------------------------------------

    /// Runs OCR on the selection in the background.
    fn ocr(&mut self, purpose: OcrUse, cx: &mut Context<Self>) {
        let quiet = matches!(purpose, OcrUse::Redact { auto: true });
        if self.busy {
            if !quiet {
                self.toast("Still analyzing…", cx);
            }
            return;
        }
        let rect = self.canvas_px();
        let image = self.image.clone();
        let width = self.width;
        let sel_gen = self.selection_gen;
        self.busy = true;
        if !quiet {
            self.toast("Reading text…", cx);
        }
        let job = cx.background_spawn(async move {
            let base = image.as_bytes(0).context("no pixels")?;
            let region = copy_region(base, width, rect);
            let mut lines = crate::platform::recognize(&region, rect.width, rect.height)?;
            for w in lines.iter_mut().flatten() {
                let (dx, dy) = (rect.x as f32, rect.y as f32);
                w.rect = Rect::new(w.rect.x0 + dx, w.rect.y0 + dy, w.rect.x1 + dx, w.rect.y1 + dy);
            }
            anyhow::Ok(lines)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if matches!(purpose, OcrUse::Redact { auto: true }) && this.selection_gen != sel_gen
                {
                    return;
                }
                match (result, purpose) {
                    (Err(_), OcrUse::Redact { auto: true }) => {}
                    (Err(e), _) => this.toast(format!("{e:#}"), cx),
                    (Ok(lines), OcrUse::CopyText) => {
                        let text = analyze::lines_to_text(&lines);
                        let msg = if text.is_empty() {
                            "No text found".to_string()
                        } else {
                            match export::copy_text(&text) {
                                Ok(()) => format!("Copied {} line(s) of text", lines.len()),
                                Err(e) => format!("{e:#}"),
                            }
                        };
                        this.toast(msg, cx);
                    }
                    (Ok(lines), OcrUse::Redact { auto }) => {
                        let pad = 2.0 * this.scale;
                        let areas = analyze::find_sensitive(&lines, pad);
                        let shapes: Vec<_> = areas
                            .into_iter()
                            .map(|rect| this.editor.make_shape(Mark::Bar { rect }, true))
                            .collect();
                        let n = shapes.len();
                        this.editor.add(shapes);
                        if n > 0 {
                            this.toast(format!("Redacted {n} · press D to show them"), cx);
                        } else if !auto {
                            this.toast("No emails or phone numbers found", cx);
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// With auto-redact on: redacts once per picked area, after the pick is finished. Moving
    /// or resizing the area redoes it; undoing the bars doesn't bring them back.
    fn maybe_auto_redact(&mut self, cx: &mut Context<Self>) {
        let e = &self.editor;
        if !self.settings.auto_redact
            || self.busy
            || e.draft.is_some()
            || e.resizing.is_some()
            || e.window_preview().is_some()
        {
            return;
        }
        let Some(sel) = e.selection else { return };
        if self.auto_redacted_for == Some(sel) {
            return;
        }
        self.auto_redacted_for = Some(sel);
        // Bars found for a previous area don't belong to this one.
        let old = self.editor.auto_redactions();
        if !old.is_empty() {
            self.editor.remove(&old);
        }
        self.ocr(OcrUse::Redact { auto: true }, cx);
    }

    fn toggle_auto_redact(&mut self, cx: &mut Context<Self>) {
        self.update_settings(|s| s.auto_redact = !s.auto_redact, cx);
        if self.settings.auto_redact {
            self.auto_redacted_for = None;
            self.maybe_auto_redact(cx);
        } else if self.editor.auto_redactions().is_empty() {
            self.toast("Auto-redact off · press D to redact", cx);
        } else {
            self.toast("Auto-redact off · press D to remove existing bars", cx);
        }
    }

    /// Hides emails and phone numbers, or removes the bars it added before.
    fn redact(&mut self, cx: &mut Context<Self>) {
        let auto = self.editor.auto_redactions();
        if auto.is_empty() {
            self.ocr(OcrUse::Redact { auto: false }, cx);
        } else {
            self.editor.remove(&auto);
            self.toast("Automatic redactions removed", cx);
        }
    }

    fn read_qr(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.toast("Still analyzing…", cx);
            return;
        }
        let rect = self.canvas_px();
        let image = self.image.clone();
        let width = self.width;
        self.busy = true;
        let job = cx.background_spawn(async move {
            image.as_bytes(0).map(|b| analyze::decode_qr(b, width, rect)).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let codes = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if codes.is_empty() {
                    this.toast("No QR code found in the selection", cx);
                } else {
                    this.panel = Panel::Qr(codes);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn auto_crop(&mut self, cx: &mut Context<Self>) {
        let rect = self.canvas_px();
        let t = analyze::trim_borders(self.base(), self.width, rect);
        if t == rect {
            return self.toast("Nothing to trim", cx);
        }
        let r = Rect::new(t.x as f32, t.y as f32, (t.x + t.width) as f32, (t.y + t.height) as f32);
        self.editor.selection = Some(r);
        self.editor.lasso = None;
        if self.editor.tool == Tool::Select {
            self.editor.set_tool(Tool::Rect);
        }
        self.toast(format!("Trimmed to {} × {}", t.width, t.height), cx);
    }

    /// Closes and starts a fresh capture after `secs` seconds, in the same mode.
    fn relaunch_delayed(&mut self, secs: u32, window: &mut Window, cx: &mut Context<Self>) {
        let spawned = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args([
                    "capture",
                    "--delay",
                    &secs.to_string(),
                    &format!("--{}", self.editor.mode.id()),
                ])
                .spawn()
        });
        match spawned {
            Ok(_) => self.close(window, cx),
            Err(e) => self.toast(format!("Couldn't restart: {e}"), cx),
        }
    }

    fn record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finishing {
            return;
        }
        let rect = self.canvas_px();
        if (rect.width & !1) < 16 || (rect.height & !1) < 16 {
            return self.toast("Selection too small to record (min 16 × 16)", cx);
        }
        self.finishing = true;
        self.editor.commit_text();
        cx.set_global(Exporting);
        self.release_gpu_images(window);
        window.remove_window();
        crate::record::start(cx, self.origin, self.scale, rect);
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.settings.save_dir();
        if let Some(dir) = crate::platform::pick_folder(hwnd(window), Some(&start)) {
            self.update_settings(|s| s.save_dir = Some(dir), cx);
        }
    }

    // ---- lifecycle -------------------------------------------------------------------------

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_gpu_images(window);
        window.remove_window();
        cx.quit();
    }

    fn release_gpu_images(&mut self, window: &mut Window) {
        let sprites = self.sprites.values().flatten().map(|e| e.image.clone());
        let loupe = self.loupe.take().map(|(_, img)| img);
        let images: Vec<_> = std::iter::once(self.image.clone())
            .chain(sprites)
            .chain(loupe)
            .chain(self.stale.drain(..))
            .collect();
        for img in images {
            if let Err(e) = window.drop_image(img) {
                eprintln!("Snappingshot: failed to release image: {e:#}");
            }
        }
    }

    /// Hides the overlay immediately, then composes and delivers off the main thread.
    fn finish(&mut self, delivery: Delivery, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.finishing, true) {
            return;
        }
        self.editor.commit_text();
        self.sync_sprites(window);
        let comp = self.editor.composition();
        let sprites: Vec<Option<Arc<Sprite>>> = comp
            .shapes
            .iter()
            .map(|s| self.sprite(s.id).and_then(SpriteEntry::to_sprite).map(Arc::new))
            .collect();
        let image = self.image.clone();
        let (w, h) = (self.width, self.height);
        let scale = self.scale;
        let display_id = self.display_id;
        let save_to = (self.settings.auto_save
            || matches!(delivery, Delivery::File | Delivery::Paint | Delivery::Share))
        .then(|| self.settings.save_dir());

        cx.set_global(Exporting);
        self.release_gpu_images(window);
        window.remove_window();

        let job = cx.background_spawn(async move {
            let bgra = image.as_bytes(0).context("captured image has no pixels")?;
            let out = export::compose(bgra, w, h, &comp, &sprites);
            drop((image, sprites));
            // Retry briefly on transient Windows clipboard lock errors, and never let a
            // clipboard hiccup abort saving, pinning, Paint, or Share.
            let mut copied = Err(anyhow::anyhow!("clipboard not attempted"));
            for attempt in 0..4 {
                copied = export::copy_to_clipboard(&out);
                if copied.is_ok() {
                    break;
                }
                if attempt < 3 {
                    std::thread::sleep(Duration::from_millis(35));
                }
            }
            if let Err(e) = copied {
                eprintln!("Snappingshot: clipboard copy failed: {e:#}");
                if delivery == Delivery::Clipboard && save_to.is_none() {
                    return Err(e);
                }
            }
            let path = match save_to {
                Some(dir) => {
                    let path = export::save_path_in(&dir);
                    export::save_png(&out, &path)?;
                    eprintln!("Snappingshot: saved {}", path.display());
                    Some(path)
                }
                None => None,
            };
            anyhow::Ok((out, path))
        });
        cx.spawn(async move |_, cx| {
            let result = job.await;
            cx.update(|cx| {
                let (out, path) = match result {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("Snappingshot: {e:#}");
                        return cx.quit();
                    }
                };
                let outcome = match (delivery, path) {
                    (Delivery::Pin, _) => return crate::pin::open(cx, out, scale, display_id),
                    (Delivery::Paint, Some(p)) => crate::platform::open_in_paint(&p),
                    (Delivery::Share, Some(p)) => spawn_share(&p),
                    _ => Ok(()),
                };
                if let Err(e) = outcome {
                    eprintln!("Snappingshot: {e:#}");
                }
                cx.quit();
            });
        })
        .detach();
    }
}

fn spawn_share(path: &std::path::Path) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe).arg("share").arg(path).spawn().context("starting share")?;
    Ok(())
}

/// The window's Win32 handle, for dialogs that must sit above it.
pub(crate) fn hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // Fully qualified: GPUI's `Window` has an inherent `window_handle` too.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Copies a region of a BGRA image into its own tightly packed buffer.
fn copy_region(bgra: &[u8], width: u32, r: PixelRect) -> Vec<u8> {
    let mut out = Vec::with_capacity((r.width * r.height * 4) as usize);
    for y in r.y..r.y + r.height {
        let start = ((y * width + r.x) * 4) as usize;
        out.extend_from_slice(&bgra[start..start + (r.width * 4) as usize]);
    }
    out
}

// ---- rendering ---------------------------------------------------------------------------

fn bounds(r: Rect, k: f32) -> Bounds<Pixels> {
    Bounds::from_corners(point(px(r.x0 / k), px(r.y0 / k)), point(px(r.x1 / k), px(r.y1 / k)))
}

fn lpt(p: Pt, k: f32) -> Point<Pixels> {
    point(px(p.x / k), px(p.y / k))
}

pub(crate) fn hsla(rgb_hex: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(rgb_hex).into();
    c.a = alpha;
    c
}

/// Live preview of the shape being drawn, in logical pixels.
enum DraftPaint {
    Outline { b: Bounds<Pixels>, ellipse: bool, color: Hsla, stroke: Pixels, fill: f32 },
    Solid { b: Bounds<Pixels>, color: Hsla },
    Blur { b: Bounds<Pixels> },
    Line { from: Point<Pixels>, to: Point<Pixels>, color: Hsla, stroke: Pixels, arrow: bool },
    Poly { points: Vec<Point<Pixels>>, color: Hsla, width: Pixels },
}

impl DraftPaint {
    fn build(d: &Draft, e: &Editor, k: f32) -> Option<Self> {
        let color = hsla(e.color, 1.0);
        let stroke = px(e.stroke * e.scale / k);
        let b = bounds(d.rect(), k);
        Some(match d.tool {
            Tool::Rect | Tool::Ellipse => Self::Outline {
                b,
                ellipse: d.tool == Tool::Ellipse,
                color,
                stroke,
                fill: FILLS[e.fill],
            },
            Tool::BlackBar => Self::Solid { b, color: hsla(0x000000, 1.0) },
            Tool::WhiteBar => Self::Solid { b, color: hsla(0xFFFFFF, 1.0) },
            Tool::Blur => Self::Blur { b },
            Tool::Line | Tool::Arrow => Self::Line {
                from: lpt(d.anchor, k),
                to: lpt(d.head(), k),
                color,
                stroke,
                arrow: d.tool == Tool::Arrow,
            },
            Tool::Pen => Self::Poly {
                points: d.points.iter().map(|p| lpt(*p, k)).collect(),
                color,
                width: stroke,
            },
            Tool::Highlighter => Self::Poly {
                points: d.points.iter().map(|p| lpt(*p, k)).collect(),
                color: hsla(e.color, 0.4),
                width: stroke * 4.0,
            },
            Tool::Select if d.points.len() > 1 => Self::Poly {
                points: d.points.iter().map(|p| lpt(*p, k)).collect(),
                color: hsla(0xFFFFFF, 0.9),
                width: px(1.5),
            },
            _ => return None,
        })
    }

    fn paint(self, window: &mut Window) {
        match self {
            Self::Outline { b, ellipse, color, stroke, fill: f } => {
                if ellipse {
                    if f > 0.0 {
                        fill_ellipse(window, b, Hsla { a: f, ..color });
                    }
                    paint_ellipse(window, b, stroke, color);
                } else {
                    if f > 0.0 {
                        window.paint_quad(fill(b, Hsla { a: f, ..color }));
                    }
                    let h = stroke * 0.5;
                    let outer = Bounds::from_corners(
                        point(b.left() - h, b.top() - h),
                        point(b.right() + h, b.bottom() + h),
                    );
                    window.paint_quad(quad(
                        outer,
                        px(0.),
                        gpui::transparent_black(),
                        stroke,
                        color,
                        BorderStyle::Solid,
                    ));
                }
            }
            Self::Solid { b, color } => window.paint_quad(fill(b, color)),
            Self::Blur { b } => {
                window.paint_quad(fill(b, hsla(0x808080, 0.55)));
                window.paint_quad(gpui::outline(b, hsla(0xFFFFFF, 0.9), BorderStyle::Dashed));
            }
            Self::Line { from, to, color, stroke, arrow } => {
                let (dx, dy) = ((to.x - from.x).as_f32(), (to.y - from.y).as_f32());
                let len = dx.hypot(dy).max(f32::EPSILON);
                let (ux, uy) = (dx / len, dy / len);
                let head = if arrow { (stroke.as_f32() * 4.0).max(12.0).min(len) } else { 0.0 };
                let end = point(to.x - px(ux * head * 0.8), to.y - px(uy * head * 0.8));
                stroke_poly(window, &[from, end], stroke, color);
                if arrow {
                    let half = head * 0.45;
                    let base = (to.x.as_f32() - ux * head, to.y.as_f32() - uy * head);
                    let mut pb = PathBuilder::fill();
                    pb.move_to(to);
                    pb.line_to(point(px(base.0 - uy * half), px(base.1 + ux * half)));
                    pb.line_to(point(px(base.0 + uy * half), px(base.1 - ux * half)));
                    pb.close();
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, color);
                    }
                }
            }
            Self::Poly { points, color, width } => stroke_poly(window, &points, width, color),
        }
    }
}

fn stroke_poly(window: &mut Window, points: &[Point<Pixels>], width: Pixels, color: Hsla) {
    let Some(first) = points.first() else { return };
    let mut pb = PathBuilder::stroke(width);
    pb.move_to(*first);
    for p in &points[1..] {
        pb.line_to(*p);
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// How the area outside the selection is dimmed.
enum UiDim {
    Rects(Vec<Bounds<Pixels>>),
    /// Everything but a freeform outline (even-odd fill: screen rectangle + outline).
    Lasso {
        screen: Bounds<Pixels>,
        points: Vec<Point<Pixels>>,
    },
}

/// Everything the paint closure needs, precomputed in logical pixels.
struct Scene {
    image: Arc<RenderImage>,
    screen: Bounds<Pixels>,
    canvas: Bounds<Pixels>,
    redactions: Vec<(Bounds<Pixels>, Arc<RenderImage>)>,
    focus_dim: Vec<Bounds<Pixels>>,
    annotations: Vec<(Bounds<Pixels>, Arc<RenderImage>)>,
    draft: Option<DraftPaint>,
    ui_dim: UiDim,
    selection: Option<(Bounds<Pixels>, bool)>,
    handles: Vec<Bounds<Pixels>>,
    cursor: Option<Point<Pixels>>,
    loupe: Option<(Bounds<Pixels>, Arc<RenderImage>)>,
    accent: Hsla,
}

impl Scene {
    fn build(o: &Overlay, k: f32) -> Self {
        let e = &o.editor;
        let canvas = e.canvas();

        let holes = e.holes();
        let focus_dim = if holes.is_empty() {
            Vec::new()
        } else {
            mask::dim_rects(&holes, canvas, k).into_iter().map(|r| bounds(r, k)).collect()
        };

        let (mut redactions, mut annotations) = (Vec::new(), Vec::new());
        for s in &e.shapes {
            if let Some(sp) = o.sprite(s.id) {
                let item = (bounds(sp.rect(), k), sp.image.clone());
                if s.is_redaction() { redactions.push(item) } else { annotations.push(item) }
            }
        }

        let selecting =
            matches!(&e.draft, Some(d) if d.tool == Tool::Select) || e.window_preview().is_some();
        let visible_sel = e.visible_selection();
        let ui_dim = match (&e.lasso, visible_sel) {
            (Some(lasso), Some(_)) if e.draft.is_none() && e.window_preview().is_none() => {
                UiDim::Lasso {
                    screen: bounds(e.bounds, k),
                    points: lasso.iter().map(|p| lpt(*p, k)).collect(),
                }
            }
            (_, Some(sel)) => UiDim::Rects(
                frame_around(e.bounds, sel).into_iter().map(|r| bounds(r, k)).collect(),
            ),
            (_, None) if e.tool == Tool::Select => UiDim::Rects(vec![bounds(e.bounds, k)]),
            (_, None) => UiDim::Rects(Vec::new()),
        };

        let show_handles = !selecting && e.draft.is_none() && e.selection != Some(e.bounds);
        let handles = match (show_handles, e.selection) {
            (true, Some(s)) => {
                let (cx, cy) = ((s.x0 + s.x1) / 2.0, (s.y0 + s.y1) / 2.0);
                [
                    (s.x0, s.y0),
                    (cx, s.y0),
                    (s.x1, s.y0),
                    (s.x1, cy),
                    (s.x1, s.y1),
                    (cx, s.y1),
                    (s.x0, s.y1),
                    (s.x0, cy),
                ]
                .into_iter()
                .map(|(x, y)| {
                    let c = lpt(Pt::new(x, y), k);
                    Bounds::from_corners(
                        point(c.x - px(3.), c.y - px(3.)),
                        point(c.x + px(3.), c.y + px(3.)),
                    )
                })
                .collect()
            }
            _ => Vec::new(),
        };

        let loupe = o.loupe.as_ref().map(|(_, img)| {
            let side = px((LOUPE_SPAN * LOUPE_ZOOM) as f32);
            let c = lpt(e.cursor, k);
            let origin = loupe_origin(c, side, bounds(e.bounds, k));
            (Bounds::new(origin, gpui::size(side, side)), img.clone())
        });

        Self {
            image: o.image.clone(),
            screen: bounds(e.bounds, k),
            canvas: bounds(canvas, k),
            redactions,
            focus_dim,
            annotations,
            draft: e.draft.as_ref().and_then(|d| DraftPaint::build(d, e, k)),
            ui_dim,
            selection: visible_sel.map(|r| (bounds(r, k), selecting)),
            handles,
            cursor: e.keyboard_active.then(|| lpt(e.cursor, k)),
            loupe,
            accent: hsla(o.settings.theme().accent, 1.0),
        }
    }

    fn paint(self, window: &mut Window) {
        let image = |window: &mut Window, b: Bounds<Pixels>, img: Arc<RenderImage>| {
            if let Err(e) = window.paint_image(b, b, Corners::default(), img, 0, false) {
                eprintln!("Snappingshot: paint_image failed: {e:#}");
            }
        };
        image(window, self.screen, self.image);

        window.with_content_mask(Some(ContentMask { bounds: self.canvas }), |window| {
            for (b, img) in self.redactions {
                image(window, b, img);
            }
            let dim = hsla(0x000000, FOCUS_DIM_ALPHA);
            for b in &self.focus_dim {
                window.paint_quad(fill(*b, dim));
            }
            for (b, img) in self.annotations {
                image(window, b, img);
            }
        });
        if let Some(d) = self.draft {
            d.paint(window);
        }

        let ui_dim = hsla(0x000000, UI_DIM_ALPHA);
        match self.ui_dim {
            UiDim::Rects(rects) => {
                for b in rects {
                    window.paint_quad(fill(b, ui_dim));
                }
            }
            UiDim::Lasso { screen, points } => {
                let mut pb = PathBuilder::fill();
                pb.move_to(screen.origin);
                pb.line_to(point(screen.right(), screen.top()));
                pb.line_to(point(screen.right(), screen.bottom()));
                pb.line_to(point(screen.left(), screen.bottom()));
                pb.close();
                if let Some(first) = points.first() {
                    pb.move_to(*first);
                    for p in &points[1..] {
                        pb.line_to(*p);
                    }
                    pb.close();
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, ui_dim);
                }
                let mut outline = points.clone();
                outline.extend(points.first().copied());
                stroke_poly(window, &outline, px(1.5), self.accent);
            }
        }

        if let Some((sel, selecting)) = self.selection {
            let style = if selecting { BorderStyle::Dashed } else { BorderStyle::Solid };
            window.paint_quad(gpui::outline(sel, self.accent, style));
        }
        for h in self.handles {
            window.paint_quad(fill(h, self.accent));
        }

        if let Some(c) = self.cursor {
            let (arm, w) = (px(9.), px(1.));
            for (color, pad) in [(hsla(0x000000, 0.8), px(1.)), (hsla(0xFFFFFF, 1.0), px(0.))] {
                let h = Bounds::from_corners(
                    point(c.x - arm - pad, c.y - w * 0.5 - pad),
                    point(c.x + arm + pad, c.y + w * 0.5 + pad),
                );
                let v = Bounds::from_corners(
                    point(c.x - w * 0.5 - pad, c.y - arm - pad),
                    point(c.x + w * 0.5 + pad, c.y + arm + pad),
                );
                window.paint_quad(fill(h, color));
                window.paint_quad(fill(v, color));
            }
        }

        if let Some((b, img)) = self.loupe {
            image(window, b, img);
            window.paint_quad(gpui::outline(b, self.accent, BorderStyle::Solid));
            // The centre pixel.
            let cell = b.size.width / LOUPE_SPAN as f32;
            let c = b.center();
            let center = Bounds::from_corners(
                point(c.x - cell * 0.5, c.y - cell * 0.5),
                point(c.x + cell * 0.5, c.y + cell * 0.5),
            );
            window.paint_quad(gpui::outline(center, hsla(0xFFFFFF, 1.0), BorderStyle::Solid));
        }
    }
}

/// Places the loupe beside the pointer, flipping to stay on screen.
fn loupe_origin(c: Point<Pixels>, side: Pixels, screen: Bounds<Pixels>) -> Point<Pixels> {
    let gap = px(24.);
    let x = if c.x + gap + side > screen.right() { c.x - gap - side } else { c.x + gap };
    let y = if c.y + gap + side + px(28.) > screen.bottom() { c.y - gap - side } else { c.y + gap };
    point(x, y)
}

fn paint_ellipse(window: &mut Window, b: Bounds<Pixels>, stroke: Pixels, color: Hsla) {
    let (rx, ry) = (b.size.width * 0.5, b.size.height * 0.5);
    if rx <= px(0.) || ry <= px(0.) {
        return;
    }
    let c = b.center();
    let mut path = PathBuilder::stroke(stroke);
    path.move_to(point(c.x + rx, c.y));
    path.arc_to(point(rx, ry), px(0.), false, true, point(c.x - rx, c.y));
    path.arc_to(point(rx, ry), px(0.), false, true, point(c.x + rx, c.y));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn fill_ellipse(window: &mut Window, b: Bounds<Pixels>, color: Hsla) {
    let (rx, ry) = (b.size.width * 0.5, b.size.height * 0.5);
    if rx <= px(0.) || ry <= px(0.) {
        return;
    }
    let c = b.center();
    let mut path = PathBuilder::fill();
    path.move_to(point(c.x + rx, c.y));
    path.arc_to(point(rx, ry), px(0.), false, true, point(c.x - rx, c.y));
    path.arc_to(point(rx, ry), px(0.), false, true, point(c.x + rx, c.y));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The four rectangles of `outer` around `inner`.
fn frame_around(outer: Rect, inner: Rect) -> Vec<Rect> {
    let i = inner.intersect(&outer);
    [
        Rect::new(outer.x0, outer.y0, outer.x1, i.y0),
        Rect::new(outer.x0, i.y1, outer.x1, outer.y1),
        Rect::new(outer.x0, i.y0, i.x0, i.y1),
        Rect::new(i.x1, i.y0, outer.x1, i.y1),
    ]
    .into_iter()
    .filter(|r| !r.is_empty())
    .collect()
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::trace::enabled() {
            self.renders += 1;
            crate::trace::mark(format_args!("render #{}", self.renders));
        }
        self.sync_sprites(window);
        self.sync_loupe();
        self.maybe_auto_redact(cx);
        let k = self.k(window);
        let scene = Scene::build(self, k);
        let screen_h = window.viewport_size().height;

        // Toolbar below the selection, else above it, else at the bottom of the screen. It
        // only moves once the selection is settled: not while a selection is being dragged
        // or resized, nor while hovering windows, where it would chase the pointer.
        let bar_h = px(40.);
        let gap = px(10.);
        let e = &self.editor;
        let settling = e.window_preview().is_some()
            || e.resizing.is_some()
            || matches!(&e.draft, Some(d) if d.tool == Tool::Select);
        if !settling {
            self.toolbar_anchor = e.visible_selection();
        }
        let toolbar_top = match self.toolbar_anchor {
            Some(sel) => {
                let (top, bottom) = (px(sel.y0 / k), px(sel.y1 / k));
                if bottom + gap + bar_h <= screen_h {
                    bottom + gap
                } else if top - gap - bar_h >= px(0.) {
                    top - gap - bar_h
                } else {
                    screen_h - bar_h - px(24.)
                }
            }
            None => screen_h - bar_h - px(24.),
        };
        // Popovers open towards the larger free space.
        let popover_up = toolbar_top > screen_h * 0.5;

        let key_ctx = if self.panel != Panel::None {
            KEY_CONTEXT_PANEL
        } else if self.editor.text.is_some() {
            KEY_CONTEXT_TEXT
        } else {
            KEY_CONTEXT
        };
        let viewport = window.viewport_size();
        div()
            .id("overlay")
            .key_context(key_ctx)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .font_family(SharedString::from(self.settings.font.clone()))
            .cursor(CursorStyle::Crosshair)
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(|this, _: &NewLine, _, cx| {
                this.editor.type_text("\n");
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Copy, w, cx| this.finish(Delivery::Clipboard, w, cx)))
            .on_action(cx.listener(|this, _: &Save, w, cx| this.finish(Delivery::File, w, cx)))
            .on_action(cx.listener(|this, _: &Pin, w, cx| this.finish(Delivery::Pin, w, cx)))
            .on_action(
                cx.listener(|this, _: &EditInPaint, w, cx| this.finish(Delivery::Paint, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Share, w, cx| this.finish(Delivery::Share, w, cx)))
            .on_action(cx.listener(|this, _: &ToggleAutoRedact, _, cx| this.toggle_auto_redact(cx)))
            .on_action(cx.listener(|this, _: &Undo, w, cx| this.run(Command::Undo, 1, w, cx)))
            .on_action(cx.listener(|this, _: &Redo, w, cx| this.run(Command::Redo, 1, w, cx)))
            .on_action(cx.listener(|this, _: &DeleteLast, w, cx| this.delete_last(w, cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.editor.select_all();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleHelp, w, cx| this.run(Command::Help, 1, w, cx)))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(canvas(|_, _, _| {}, move |_, _, window, _| scene.paint(window)).size_full())
            .children(self.floating(k, window.viewport_size()))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w_full()
                    .top(toolbar_top)
                    .flex()
                    .justify_center()
                    .child(self.toolbar(viewport.width, cx)),
            )
            .when(matches!(self.panel, Panel::More | Panel::Qr(_)), |el| {
                let available_h = if popover_up {
                    toolbar_top - px(16.)
                } else {
                    screen_h - toolbar_top - px(64.)
                };
                let max_h = available_h.max(px(160.));
                let max_w = (viewport.width - px(32.)).max(px(260.));
                let content = match &self.panel {
                    Panel::Qr(codes) => {
                        self.qr_panel(codes.clone(), max_w, max_h, cx).into_any_element()
                    }
                    _ => self.more_panel(max_w, max_h, cx).into_any_element(),
                };
                let holder = div().absolute().left_0().w_full().flex().justify_center();
                let holder = if popover_up {
                    holder.bottom(screen_h - toolbar_top + px(8.))
                } else {
                    holder.top(toolbar_top + px(48.))
                };
                el.child(holder.child(content))
            })
            .when(self.panel == Panel::Help, |el| el.child(self.help_panel(viewport, cx)))
            .when_some(self.toast.clone(), |el, msg| {
                let top = if self.panel != Panel::None {
                    px(16.)
                } else if popover_up {
                    toolbar_top - px(40.)
                } else {
                    toolbar_top + px(48.)
                };
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .w_full()
                        .top(top)
                        .flex()
                        .justify_center()
                        .child(panel(self.settings.theme(), div()).px_3().py_1().child(msg)),
                )
            })
    }
}

// ---- floating labels (text being typed, measurements, sticker preview, loupe colour) -----

impl Overlay {
    fn floating(&self, k: f32, viewport: gpui::Size<Pixels>) -> Vec<gpui::AnyElement> {
        let e = &self.editor;
        let t = self.settings.theme();
        let mut out = Vec::new();

        if let Some(text) = &e.text {
            let at = lpt(text.at, k);
            let size = px(e.text_size() / k);
            let lines: Vec<String> = text.text.split('\n').map(str::to_owned).collect();
            let last = lines.len() - 1;
            out.push(
                div()
                    .absolute()
                    .left(at.x + px(2.))
                    .top(at.y + px(2.))
                    .font_family(render::TEXT_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(size)
                    .line_height(size * 1.33)
                    .text_color(hsla(e.color, 1.0))
                    .border_1()
                    .border_color(hsla(t.accent, 0.8))
                    .border_dashed()
                    .children(lines.into_iter().enumerate().map(move |(i, l)| {
                        let caret = if i == last { "▏" } else { "" };
                        div().whitespace_nowrap().child(format!("{l}{caret}"))
                    }))
                    .into_any_element(),
            );
        }

        if let Some(d) = &e.draft
            && matches!(d.tool, Tool::Line | Tool::Arrow)
        {
            let to = d.head();
            let (dx, dy) = (to.x - d.anchor.x, to.y - d.anchor.y);
            let len = dx.hypot(dy);
            let angle = (-dy).atan2(dx).to_degrees();
            let at = lpt(to, k);
            let badge_w = px(130.);
            let badge_h = px(24.);
            let x = if at.x + px(12.) + badge_w > viewport.width - px(8.) {
                (at.x - badge_w - px(12.)).max(px(8.))
            } else {
                (at.x + px(12.)).max(px(8.))
            };
            let y = if at.y + px(12.) + badge_h > viewport.height - px(8.) {
                (at.y - badge_h - px(12.)).max(px(8.))
            } else {
                (at.y + px(12.)).max(px(8.))
            };
            out.push(
                div()
                    .absolute()
                    .left(x)
                    .top(y)
                    .child(
                        panel(t, div())
                            .px_2()
                            .text_xs()
                            .child(format!("{len:.0} px · {angle:.0}°")),
                    )
                    .into_any_element(),
            );
        }

        if e.tool == Tool::Sticker && e.draft.is_none() {
            let c = lpt(e.cursor, k);
            let size = px(e.sticker_size() / k);
            out.push(
                div()
                    .absolute()
                    .left(c.x - size * 0.5)
                    .top(c.y - size * 0.62)
                    .opacity(0.75)
                    .font_family(render::EMOJI_FONT)
                    .text_size(size)
                    .child(STICKERS[e.sticker % STICKERS.len()])
                    .into_any_element(),
            );
        }

        if self.loupe.is_some() {
            let side = px((LOUPE_SPAN * LOUPE_ZOOM) as f32);
            let c = lpt(e.cursor, k);
            let origin = loupe_origin(c, side, bounds(e.bounds, k));
            let p = e.cursor;
            let (x, y) = ((p.x as u32).min(self.width - 1), (p.y as u32).min(self.height - 1));
            let rgb = analyze::pixel_rgb(self.base(), self.width, x, y);
            let label_w = px(156.);
            let label_h = px(24.);
            let lx = origin.x.min((viewport.width - label_w - px(8.)).max(px(8.))).max(px(8.));
            let ly = if origin.y + side + px(4.) + label_h > viewport.height - px(8.) {
                (origin.y - label_h - px(4.)).max(px(8.))
            } else {
                origin.y + side + px(4.)
            };
            out.push(
                div()
                    .absolute()
                    .left(lx)
                    .top(ly)
                    .child(
                        panel(t, div())
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .text_xs()
                            .child(div().size(px(10.)).rounded_sm().bg(hsla(rgb, 1.0)))
                            .child(format!("#{rgb:06X}  {x},{y}")),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

// ---- toolbar & panels ----------------------------------------------------------------------

fn button(t: &Theme, id: impl Into<SharedString>, active: bool) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let (hover, on_accent) = (hsla(t.raised, 1.0), hsla(t.on_accent, 1.0));
    div()
        .id(gpui::ElementId::Name(id))
        .flex()
        .items_center()
        .gap_1()
        .h(px(28.))
        .px_2()
        .rounded(px(5.))
        .cursor_pointer()
        .text_color(hsla(t.text, 1.0))
        .when(active, |b| b.bg(hsla(t.accent, 1.0)).text_color(on_accent))
        .when(!active, |b| b.hover(move |s| s.bg(hover)))
        // Keep toolbar clicks from starting a selection on the canvas underneath.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A square icon button whose name and shortcut live in a tooltip.
fn icon_button(
    t: &'static Theme,
    id: &'static str,
    i: Icon,
    active: bool,
    label: &'static str,
    key: Option<&'static str>,
) -> gpui::Stateful<gpui::Div> {
    let fg = hsla(if active { t.on_accent } else { t.text }, 1.0);
    button(t, id, active)
        .w(px(30.))
        .justify_center()
        .child(icon(i, fg))
        .tooltip(Tooltip::text(label, key, t))
}

const MENU_ITEM_W: f32 = 232.0;

/// A row in the More panel: icon, label and its key, so the panel doubles as a cheat sheet.
fn menu_item(
    t: &'static Theme,
    id: impl Into<SharedString>,
    i: Icon,
    label: impl Into<SharedString>,
    key: &'static str,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    let fg = hsla(if active { t.on_accent } else { t.text }, 1.0);
    let key_color = hsla(if active { t.on_accent } else { t.muted }, 1.0);
    button(t, id, active)
        .w(px(MENU_ITEM_W))
        .gap_2()
        .child(icon(i, fg))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        )
        .child(div().flex_none().text_xs().text_color(key_color).child(key))
}

fn tool_icon(tool: Tool) -> Icon {
    match tool {
        Tool::Select => Icon::Select,
        Tool::Rect => Icon::Rect,
        Tool::Ellipse => Icon::Ellipse,
        Tool::Arrow => Icon::Arrow,
        Tool::Line => Icon::Line,
        Tool::Pen => Icon::Pen,
        Tool::Highlighter => Icon::Highlighter,
        Tool::Text => Icon::Text,
        Tool::Sticker => Icon::Sticker,
        Tool::BlackBar => Icon::BlackBar,
        Tool::WhiteBar => Icon::WhiteBar,
        Tool::Blur => Icon::Blur,
        Tool::Eraser => Icon::Eraser,
        Tool::Picker => Icon::Picker,
    }
}

fn mode_icon(mode: SnipMode) -> Icon {
    match mode {
        SnipMode::Region => Icon::ModeRegion,
        SnipMode::Freeform => Icon::ModeFreeform,
        SnipMode::Window => Icon::ModeWindow,
        SnipMode::Screen => Icon::ModeScreen,
    }
}

fn separator(t: &Theme) -> impl IntoElement {
    div().w(px(1.)).h(px(18.)).mx_1().bg(hsla(t.border, 1.0))
}

/// The floating panel look shared by the toolbar and the panels.
fn panel(t: &Theme, div: gpui::Div) -> gpui::Div {
    div.rounded(px(6.))
        .bg(hsla(t.surface, 0.98))
        .border_1()
        .border_color(hsla(t.border, 1.0))
        .shadow(t.hard_shadow(3.))
        .text_sm()
        .text_color(hsla(t.text, 1.0))
        .cursor(CursorStyle::Arrow)
}

fn section(t: &Theme, title: &'static str) -> gpui::Div {
    div().w_full().pt_2().pb_1().text_xs().text_color(hsla(t.muted, 1.0)).child(title)
}

impl Overlay {
    fn toolbar(&self, viewport_w: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.settings.theme();
        let (muted, accent) = (hsla(t.muted, 1.0), hsla(t.accent, 1.0));
        let e = &self.editor;
        // Live while dragging a selection.
        let sel = e.visible_selection().unwrap_or_else(|| e.canvas());
        let size_label =
            format!("{} × {}", sel.width().round() as u32, sel.height().round() as u32);

        let mode = e.mode;
        let mode_label = match mode {
            SnipMode::Region => "Mode: region",
            SnipMode::Freeform => "Mode: freeform",
            SnipMode::Window => "Mode: window",
            SnipMode::Screen => "Mode: full screen",
        };
        let mode_button = icon_button(t, "mode", mode_icon(mode), false, mode_label, Some("m"))
            .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode.next(), cx)));

        // Only the everyday tools; the rest are in More. A less common tool that is active
        // is shown too, so the current tool is always visible.
        let tools = Tool::ALL.into_iter().filter(|t| t.is_everyday() || *t == e.tool).map(|tool| {
            icon_button(
                t,
                tool.label(),
                tool_icon(tool),
                e.tool == tool,
                tool.label(),
                Some(tool.key()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.editor.set_tool(tool);
                cx.notify();
            }))
        });

        let custom = (!PALETTE.iter().any(|(c, _)| *c == e.color)).then_some((e.color, "Picked"));
        let colors = PALETTE.into_iter().chain(custom).map(|(color, name)| {
            let active = e.color == color;
            div()
                .id(gpui::ElementId::Name(format!("color-{color:06X}").into()))
                .size(px(15.))
                .rounded(px(4.))
                .cursor_pointer()
                .bg(hsla(color, 1.0))
                .border_2()
                .border_color(if active { accent } else { hsla(t.border, 1.0) })
                .tooltip(Tooltip::text(name, Some("tab"), t))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editor.set_color(color);
                    cx.notify();
                }))
        });

        panel(t, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .max_w((viewport_w - px(16.)).max(px(320.)))
            .min_h(px(40.))
            .px_2()
            .py_1()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(mode_button)
            .child(separator(t))
            .children(tools)
            .child(separator(t))
            .child(div().flex().items_center().gap_1().px_1().children(colors))
            .child(
                icon_button(t, "focus", Icon::Spotlight, e.focus, "Spotlight dim", Some("f"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editor.focus = !this.editor.focus;
                        cx.notify();
                    })),
            )
            .child(
                icon_button(t, "thinner", Icon::Minus, false, "Thinner / smaller", Some("["))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editor.adjust_stroke(-1.0);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(26.))
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("{}", e.stroke)),
            )
            .child(
                icon_button(t, "thicker", Icon::Plus, false, "Thicker / bigger", Some("]"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editor.adjust_stroke(1.0);
                        cx.notify();
                    })),
            )
            .child(separator(t))
            .child(
                icon_button(t, "undo", Icon::Undo, false, "Undo", Some("ctrl-z / u"))
                    .when(!e.can_undo(), |b| b.opacity(0.35))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Command::Undo, 1, w, cx))),
            )
            .child(
                icon_button(t, "redo", Icon::Redo, false, "Redo", Some("ctrl-y / ctrl-r"))
                    .when(!e.can_redo(), |b| b.opacity(0.35))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Command::Redo, 1, w, cx))),
            )
            .child(
                icon_button(t, "copy", Icon::Copy, false, "Copy", Some("enter / ctrl-c")).on_click(
                    cx.listener(|this, _, w, cx| this.finish(Delivery::Clipboard, w, cx)),
                ),
            )
            .child(
                icon_button(t, "save", Icon::Save, false, "Save PNG", Some("ctrl-s"))
                    .on_click(cx.listener(|this, _, w, cx| this.finish(Delivery::File, w, cx))),
            )
            .child(
                icon_button(
                    t,
                    "more",
                    Icon::More,
                    self.panel == Panel::More,
                    "More tools & actions",
                    Some("M"),
                )
                .on_click(cx.listener(|this, _, w, cx| this.run(Command::More, 1, w, cx))),
            )
            .child(separator(t))
            .child(
                icon_button(
                    t,
                    "help",
                    Icon::Help,
                    self.panel == Panel::Help,
                    "Keys & settings",
                    Some("?"),
                )
                .on_click(cx.listener(|this, _, w, cx| this.run(Command::Help, 1, w, cx))),
            )
            .child(
                icon_button(t, "close", Icon::Close, false, "Close", Some("esc"))
                    .on_click(cx.listener(|this, _, w, cx| this.close(w, cx))),
            )
            .child(separator(t))
            .child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(t.border, 1.0))
                    .bg(hsla(t.raised, 1.0))
                    .text_xs()
                    .text_color(muted)
                    .child(size_label),
            )
            .when_some(self.vim.pending_display(), |el, p| {
                el.child(div().px_1().text_xs().text_color(accent).child(p))
            })
    }

    fn more_panel(&self, max_w: Pixels, max_h: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.settings.theme();
        let e = &self.editor;

        let tool = |tool: Tool| {
            menu_item(
                t,
                format!("more-{}", tool.key()),
                tool_icon(tool),
                tool.label(),
                tool.key(),
                e.tool == tool,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.editor.set_tool(tool);
                this.panel = Panel::None;
                cx.notify();
            }))
        };
        let action =
            |id: &'static str, i: Icon, label: SharedString, key: &'static str, cmd: Command| {
                menu_item(t, id, i, label, key, false).on_click(cx.listener(
                    move |this, _, w, cx| {
                        this.panel = Panel::None;
                        this.run(cmd, 1, w, cx);
                    },
                ))
            };
        let deliver =
            |id: &'static str, i: Icon, label: &'static str, key: &'static str, d: Delivery| {
                menu_item(t, id, i, label, key, false)
                    .on_click(cx.listener(move |this, _, w, cx| this.finish(d, w, cx)))
            };
        // Up to three columns, reflowing cleanly on narrow or portrait monitors.
        let grid_w = px((max_w.as_f32() - 24.0).clamp(MENU_ITEM_W, MENU_ITEM_W * 3.0 + 8.0));
        let grid = || div().flex().flex_wrap().gap_1().w(grid_w);

        let stickers = STICKERS.iter().enumerate().map(|(i, s)| {
            button(t, format!("sticker-{i}"), e.sticker == i && e.tool == Tool::Sticker)
                .font_family(render::EMOJI_FONT)
                .text_size(px(18.))
                .child(*s)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editor.sticker = i;
                    this.editor.set_tool(Tool::Sticker);
                    this.editor.sticker = i;
                    this.panel = Panel::None;
                    cx.notify();
                }))
        });

        let modes = SnipMode::ALL.into_iter().map(|mode| {
            menu_item(
                t,
                format!("mode-{}", mode.id()),
                mode_icon(mode),
                mode.label(),
                "m",
                e.mode == mode,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.panel = Panel::None;
                this.set_mode(mode, cx);
            }))
        });

        let redact_label: SharedString = if e.auto_redactions().is_empty() {
            "Redact emails & phones".into()
        } else {
            "Unredact emails & phones".into()
        };
        let fill_label: SharedString = format!("Fill: {}%", (FILLS[e.fill] * 100.0) as u32).into();
        let shadow_label: SharedString =
            if e.shadow { "Shadow: on".into() } else { "Shadow: off".into() };
        let loupe_label: SharedString =
            if self.loupe_on { "Magnifier: on".into() } else { "Magnifier: off".into() };

        panel(t, div())
            .id("more")
            .max_h(max_h)
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .p_3()
            .flex()
            .flex_col()
            .child(div().flex().items_center().justify_between().child(section(t, "TOOLS")).child(
                icon_button(t, "more-close", Icon::Close, false, "Close", Some("esc")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.panel = Panel::None;
                        cx.notify();
                    }),
                ),
            ))
            .child(
                grid().children(
                    [
                        Tool::Line,
                        Tool::Highlighter,
                        Tool::Sticker,
                        Tool::WhiteBar,
                        Tool::Eraser,
                        Tool::Picker,
                    ]
                    .map(tool),
                ),
            )
            .child(div().flex().gap_1().pt_1().children(stickers))
            .child(section(t, "STYLE"))
            .child(
                grid()
                    .child(action("fill", Icon::Fill, fill_label, "F", Command::CycleFill))
                    .child(action("shadow", Icon::Shadow, shadow_label, "S", Command::ToggleShadow))
                    .child(action("loupe", Icon::Loupe, loupe_label, "Z", Command::ToggleLoupe)),
            )
            .child(section(t, "CAPTURE"))
            .child(
                grid()
                    .children(modes)
                    .child(action(
                        "delay3",
                        Icon::Timer,
                        "Again in 3 s".into(),
                        "W",
                        Command::Delay(3),
                    ))
                    .child(action(
                        "delay5",
                        Icon::Timer,
                        "Again in 5 s".into(),
                        "5W",
                        Command::Delay(5),
                    ))
                    .child(action(
                        "delay10",
                        Icon::Timer,
                        "Again in 10 s".into(),
                        "10W",
                        Command::Delay(10),
                    ))
                    .child(action(
                        "record",
                        Icon::Record,
                        "Record video".into(),
                        "R",
                        Command::Record,
                    )),
            )
            .child(section(t, "SELECTION"))
            .child(
                grid()
                    .child(action(
                        "copy-text",
                        Icon::CopyText,
                        "Copy text".into(),
                        "Y",
                        Command::CopyText,
                    ))
                    .child(action("redact", Icon::Redact, redact_label, "D", Command::Redact))
                    .child(
                        menu_item(
                            t,
                            "auto-redact-item",
                            if self.settings.auto_redact { Icon::Checked } else { Icon::Unchecked },
                            "Auto-redact every snip",
                            "ctrl-shift-d",
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_auto_redact(cx))),
                    )
                    .child(action("qr", Icon::Qr, "Read QR code".into(), "Q", Command::Qr))
                    .child(action(
                        "autocrop",
                        Icon::Crop,
                        "Trim plain borders".into(),
                        "B",
                        Command::AutoCrop,
                    )),
            )
            .child(section(t, "SEND TO"))
            .child(
                grid()
                    .child(deliver("pin", Icon::Pin, "Pin on top", "ctrl-p", Delivery::Pin))
                    .child(deliver(
                        "paint",
                        Icon::Paint,
                        "Edit in Paint",
                        "ctrl-e",
                        Delivery::Paint,
                    ))
                    .child(deliver(
                        "share",
                        Icon::Share,
                        "Share…",
                        "ctrl-shift-s",
                        Delivery::Share,
                    )),
            )
    }

    fn qr_panel(
        &self,
        codes: Vec<String>,
        max_w: Pixels,
        max_h: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.settings.theme();
        let text_w = px((max_w.as_f32() - 180.0).clamp(160.0, 380.0));
        let rows = codes.into_iter().enumerate().map(|(i, code)| {
            let openable = analyze::is_openable(&code);
            let shown: String = if code.chars().count() > 80 {
                code.chars().take(77).chain("…".chars()).collect()
            } else {
                code.clone()
            };
            let copy_code = code.clone();
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon(Icon::Qr, hsla(t.text, 1.0)))
                .child(div().w(text_w).overflow_hidden().whitespace_nowrap().child(shown))
                .child(
                    button(t, format!("qr-copy-{i}"), false)
                        .child(icon(Icon::Copy, hsla(t.text, 1.0)))
                        .child("Copy")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let msg = match export::copy_text(&copy_code) {
                                Ok(()) => "Copied".to_string(),
                                Err(e) => format!("{e:#}"),
                            };
                            this.panel = Panel::None;
                            this.toast(msg, cx);
                        })),
                )
                .when(openable, |el| {
                    el.child(
                        button(t, format!("qr-open-{i}"), false)
                            .child(icon(Icon::Link, hsla(t.text, 1.0)))
                            .child("Open")
                            .on_click(cx.listener(move |this, _, w, cx| {
                                match crate::platform::open_url(code.trim()) {
                                    Ok(()) => this.close(w, cx),
                                    Err(e) => this.toast(format!("{e:#}"), cx),
                                }
                            })),
                    )
                })
        });
        panel(t, div())
            .id("qr")
            .max_h(max_h)
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div().flex().items_center().justify_between().child(section(t, "QR CODE")).child(
                    icon_button(t, "qr-close", Icon::Close, false, "Close", Some("esc")).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.panel = Panel::None;
                            cx.notify();
                        }),
                    ),
                ),
            )
            .children(rows)
    }

    fn help_panel(&self, viewport: gpui::Size<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.settings.theme();
        let text = hsla(t.text, 1.0);
        let content_w = px((viewport.width.as_f32() - 64.0).clamp(320.0, 560.0));
        // An outlined chip: icon + current value; click cycles.
        let chip = |id: &'static str, i: Icon, value: SharedString, tip, key| {
            button(t, id, false)
                .border_1()
                .border_color(hsla(t.border, 1.0))
                .gap_2()
                .child(icon(i, text))
                .child(value)
                .tooltip(Tooltip::text(tip, key, t))
        };
        let check = |on: bool| {
            icon(
                if on { Icon::Checked } else { Icon::Unchecked },
                if on { hsla(t.accent, 1.0) } else { text },
            )
        };
        let folder = self.settings.save_dir();
        let folder_name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.display().to_string());
        let settings = div()
            .pt_3()
            .flex()
            .flex_wrap()
            .gap_2()
            .w(content_w)
            .child(
                chip(
                    "theme",
                    Icon::Theme,
                    t.name.into(),
                    "Theme (right-click: previous)",
                    Some("t"),
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.update_settings(|s| s.cycle_theme(), cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.update_settings(|s| s.cycle_theme_back(), cx);
                    }),
                ),
            )
            .child(
                chip(
                    "font",
                    Icon::Font,
                    self.settings.font_label().to_owned().into(),
                    "Font (right-click: previous)",
                    Some("T"),
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.update_settings(|s| s.cycle_font(), cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.update_settings(|s| s.cycle_font_back(), cx);
                    }),
                ),
            )
            .child(
                button(t, "auto-save", false)
                    .border_1()
                    .border_color(hsla(t.border, 1.0))
                    .gap_2()
                    .child(check(self.settings.auto_save))
                    .child("Auto-save")
                    .tooltip(Tooltip::text("Also save a PNG every time you copy", None, t))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(|s| s.auto_save = !s.auto_save, cx)
                    })),
            )
            .child(
                button(t, "auto-redact", false)
                    .border_1()
                    .border_color(hsla(t.border, 1.0))
                    .gap_2()
                    .child(check(self.settings.auto_redact))
                    .child("Auto-redact")
                    .tooltip(Tooltip::text(
                        "Hide emails & phone numbers as soon as you pick an area (D shows them)",
                        Some("ctrl-shift-d"),
                        t,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_auto_redact(cx))),
            )
            .child(
                chip(
                    "folder",
                    Icon::Folder,
                    folder_name.into(),
                    "Save folder (click to change)",
                    None,
                )
                .on_click(cx.listener(|this, _, w, cx| this.choose_folder(w, cx))),
            )
            .child(
                button(t, "default-shortcut", false)
                    .border_1()
                    .border_color(hsla(t.border, 1.0))
                    .gap_2()
                    .child(check(self.default_shortcut))
                    .child("Win + Shift + S")
                    .tooltip(Tooltip::text(
                        if self.default_shortcut {
                            "Opens Snappingshot · click to restore Snipping Tool"
                        } else {
                            "Install: Start Menu, run at login, replace Snipping Tool"
                        },
                        None,
                        t,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_default_shortcut(cx))),
            );
        let max_h = (viewport.height - px(64.)).max(px(220.));
        div().absolute().inset_0().flex().items_center().justify_center().child(
            help_rows(t, content_w, cx).max_h(max_h).overflow_y_scroll().child(settings).when_some(
                self.shortcut_error.clone(),
                |el, err| {
                    el.child(div().pt_1().text_xs().text_color(hsla(t.danger, 1.0)).child(err))
                },
            ),
        )
    }
}

fn help_rows(
    t: &'static Theme,
    content_w: Pixels,
    cx: &mut Context<Overlay>,
) -> gpui::Stateful<gpui::Div> {
    const ROWS: &[(&str, &str)] = &[
        ("m · ctrl-a", "mode: region → freeform → window → full screen · select all"),
        ("hjkl · ←↓↑→", "move 1px (shift ×10) · w b { } 50px · 0 $ gg G edges"),
        ("ctrl-d / u · 25l", "½ screen · counts"),
        ("v · space · shift+drag", "start / end shape · pick window · constrain square / 15°"),
        ("shift+enter · esc", "new line in text · cancel text / panel / close"),
        ("o · Z · t / T", "swap corner · magnifier loupe · cycle theme / font"),
        ("tab · [ ] · F · S · f", "colour · size · fill · shadow · spotlight"),
        ("ctrl-z / u · ctrl-y / ctrl-r", "undo · redo"),
        ("del / backspace / dd", "delete last shape"),
        ("Y · D · Q · B", "copy text · redact / unredact emails & phones · QR · trim borders"),
        ("ctrl-shift-d", "auto-redact every snip on / off"),
        ("W · 5W · R", "capture again in 3 / 5 s · record video"),
        ("enter / ctrl-c / y · ctrl-s", "copy · save PNG"),
        ("ctrl-p · ctrl-e · ctrl-shift-s", "pin · Paint · share"),
        ("M · ? / F1 · q · esc", "more · help · close"),
    ];
    let (accent, muted) = (hsla(t.accent, 1.0), hsla(t.muted, 1.0));
    let key_w = px((content_w.as_f32() * 0.38).clamp(130.0, 210.0));
    let tools = Tool::ALL.into_iter().map(move |tool| {
        div()
            .id(gpui::ElementId::Name(format!("help-{}", tool.key()).into()))
            .flex()
            .items_center()
            .gap_1()
            .child(icon(tool_icon(tool), hsla(t.text, 1.0)))
            .child(div().text_color(accent).child(tool.key()))
            .tooltip(Tooltip::text(tool.label(), None, t))
    });
    panel(t, div())
        .id("help")
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .gap_1()
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w(content_w)
                .pb_1()
                .child(section(t, "KEYS & SETTINGS"))
                .child(
                    icon_button(t, "help-close", Icon::Close, false, "Close", Some("esc"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.panel = Panel::None;
                            cx.notify();
                        })),
                ),
        )
        .child(div().flex().flex_wrap().w(content_w).gap_3().pb_2().children(tools))
        .children(ROWS.iter().map(|(keys, what)| {
            div()
                .flex()
                .w(content_w)
                .gap_4()
                .child(div().flex_none().w(key_w).text_color(accent).child(*keys))
                .child(div().flex_1().min_w_0().text_color(muted).child(*what))
        }))
}
