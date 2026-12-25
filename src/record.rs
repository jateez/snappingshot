//! Screen recording of the selection to an MP4 (H.264), using Windows Graphics Capture and
//! the Media Foundation encoder (via `windows-capture`).
//!
//! A small control bar (elapsed time + stop) floats next to the recorded area. It is
//! excluded from capture, so it never appears in the video. Frames are cropped on the GPU
//! side by `windows-capture` and streamed straight to the encoder: nothing accumulates in
//! memory however long the recording runs. Video only; audio is not recorded yet.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Context, FocusHandle, KeyBinding, MouseButton, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, actions, div, point,
    prelude::*, px, size,
};

use crate::{
    geometry::PixelRect,
    icons::{Icon, icon},
    overlay::hsla,
    theme::{Settings, Theme},
};

actions!(record, [StopRecording]);

const KEY_CONTEXT: &str = "Record";
const BAR_W: f32 = 204.0;
const BAR_H: f32 = 40.0;

/// Starts recording `rect` (image pixels of the monitor at `origin`) and shows the bar.
pub fn start(cx: &mut App, origin: (i32, i32), scale: f32, rect: PixelRect) {
    // H.264 needs even dimensions.
    let crop = PixelRect { width: rect.width & !1, height: rect.height & !1, ..rect };
    if crop.width < 16 || crop.height < 16 {
        eprintln!("Snappingshot: the area is too small to record");
        cx.quit();
        return;
    }
    let path = output_path();
    cx.bind_keys([KeyBinding::new("escape", StopRecording, Some(KEY_CONTEXT))]);

    // Where the bar goes, in logical screen coordinates: below the area, else above, else
    // inside its bottom edge.
    let s = scale.max(0.1);
    let (ox, oy) = (origin.0 as f32 / s, origin.1 as f32 / s);
    let area_bottom = oy + (crop.y + crop.height) as f32 / s;
    let area_top = oy + crop.y as f32 / s;
    let center_x = ox + (crop.x as f32 + crop.width as f32 / 2.0) / s;
    let display = cx.displays().into_iter().find(|d| {
        let b = d.bounds();
        let (x, y) = (b.origin.x.as_f32(), b.origin.y.as_f32());
        (x - ox).abs() < 2.0 && (y - oy).abs() < 2.0
    });
    let work = display.as_ref().map(|d| d.visible_bounds());
    let screen_left = work.map(|b| b.origin.x.as_f32()).unwrap_or(ox);
    let screen_top = work.map(|b| b.origin.y.as_f32()).unwrap_or(oy);
    let screen_right = work.map(|b| (b.origin.x + b.size.width).as_f32()).unwrap_or(f32::MAX);
    let screen_bottom = work.map(|b| (b.origin.y + b.size.height).as_f32()).unwrap_or(f32::MAX);
    let y = if area_bottom + 8.0 + BAR_H <= screen_bottom {
        area_bottom + 8.0
    } else if area_top - 8.0 - BAR_H >= screen_top {
        area_top - 8.0 - BAR_H
    } else {
        (area_bottom - BAR_H - 8.0)
            .clamp(screen_top + 8.0, (screen_bottom - BAR_H - 8.0).max(screen_top + 8.0))
    };
    let x = (center_x - BAR_W / 2.0)
        .clamp(screen_left + 8.0, (screen_right - BAR_W - 8.0).max(screen_left + 8.0));
    let bounds = Bounds::new(point(px(x), px(y)), size(px(BAR_W), px(BAR_H)));

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: display.map(|d| d.id()),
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
        crate::trace::mark("recording bar open");
        let hwnd = crate::overlay::hwnd(window);
        if let Some(h) = hwnd {
            crate::platform::exclude_from_capture(h);
            crate::platform::force_foreground(h);
        }
        let view = cx.new(|cx| RecordBar::new(origin, crop, path, hwnd, cx));
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        // Closing the bar any other way (Alt+F4, taskbar) must still finalize the video
        // and end the process, so route it through Stop.
        let bar = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = bar.update(cx, |bar, cx| bar.stop(window, cx));
            false
        });
        view
    });
    crate::overlay::quit_if_not_opened(opened, "recording bar", cx);
    cx.activate(true);
}

/// `<Videos>/Screen Recordings/rec-YYYYMMDD-HHMMSS.mp4`
fn output_path() -> PathBuf {
    let dir = dirs::video_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Screen Recordings");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("rec-{}.mp4", crate::platform::local_timestamp()))
}

struct RecordBar {
    theme: &'static Theme,
    focus: FocusHandle,
    started: Instant,
    session: Option<backend::Session>,
    path: PathBuf,
    error: Option<String>,
    stopping: bool,
}

impl RecordBar {
    fn new(
        origin: (i32, i32),
        crop: PixelRect,
        path: PathBuf,
        hwnd: Option<isize>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (session, error) = match backend::Session::start(origin, crop, path.clone()) {
            Ok(s) => (Some(s), None),
            Err(e) => {
                eprintln!("Snappingshot: recording failed: {e:#}");
                (None, Some("Recording failed".to_string()))
            }
        };
        // Tick the elapsed-time label twice a second.
        cx.spawn(async move |this, cx| {
            // The overlay window closes after this one opens, and Windows then activates
            // whatever was under it; take focus back once it's gone so Esc stops recording.
            cx.background_executor().timer(Duration::from_millis(200)).await;
            if let Some(h) = hwnd {
                crate::platform::force_foreground(h);
            }
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let alive = this.update(cx, |this, cx| {
                    cx.notify();
                    !this.stopping
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        Self {
            theme: Settings::load().theme(),
            focus: cx.focus_handle(),
            started: Instant::now(),
            session,
            path,
            error,
            stopping: false,
        }
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.stopping, true) {
            return;
        }
        let session = self.session.take();
        let path = self.path.clone();
        window.remove_window();
        let job = cx.background_spawn(async move {
            match session {
                Some(s) => s.finish().map(|()| Some(path)),
                None => Ok(None),
            }
        });
        cx.spawn(async move |_, cx| {
            match job.await {
                Ok(Some(path)) => {
                    eprintln!("Snappingshot: saved {}", path.display());
                    let _ = crate::platform::reveal(&path);
                }
                Ok(None) => {}
                Err(e) => eprintln!("Snappingshot: finishing the recording failed: {e:#}"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    }
}

impl Render for RecordBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let secs = self.started.elapsed().as_secs();
        let label = match &self.error {
            Some(e) => e.clone(),
            None => format!("{:02}:{:02}", secs / 60, secs % 60),
        };
        let blink = secs.is_multiple_of(2) && self.error.is_none();
        div()
            .id("record-bar")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &StopRecording, w, cx| this.stop(w, cx)))
            .size_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(hsla(t.surface, 1.0))
            .border_1()
            .border_color(hsla(t.border, 1.0))
            .text_sm()
            .text_color(hsla(t.text, 1.0))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
            .child(
                div()
                    .size(px(10.))
                    .rounded_full()
                    .bg(hsla(t.danger, if blink { 1.0 } else { 0.35 })),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(label))
            .child(
                div()
                    .id("stop")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(28.))
                    .rounded_md()
                    .cursor_pointer()
                    .bg(hsla(t.danger, 1.0))
                    .text_color(hsla(0xFFFFFF, 1.0))
                    .child(icon(Icon::Stop, hsla(0xFFFFFF, 1.0)))
                    .child(if self.error.is_some() { "Close" } else { "Stop" })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, w, cx| this.stop(w, cx))),
            )
    }
}

#[cfg(windows)]
mod backend {
    use std::path::PathBuf;

    use anyhow::{Context as _, Result, anyhow};
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
    };
    use windows_capture::{
        capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
        encoder::{
            AudioSettingsBuilder, ContainerSettingsBuilder, VideoEncoder, VideoSettingsBuilder,
        },
        frame::Frame,
        graphics_capture_api::InternalCaptureControl,
        monitor::Monitor,
        settings::{
            ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
            MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
        },
    };

    use crate::geometry::PixelRect;

    pub struct Flags {
        crop: PixelRect,
        path: PathBuf,
    }

    pub struct Recorder {
        encoder: Option<VideoEncoder>,
        crop: PixelRect,
    }

    impl GraphicsCaptureApiHandler for Recorder {
        type Flags = Flags;
        type Error = anyhow::Error;

        fn new(ctx: Context<Flags>) -> Result<Self> {
            let Flags { crop, path } = ctx.flags;
            let encoder = VideoEncoder::new(
                VideoSettingsBuilder::new(crop.width, crop.height)
                    .frame_rate(30)
                    // Screen content compresses well; the encoder runs near constant
                    // bitrate, so this sets the file size (~45 MB a minute).
                    .bitrate(6_000_000),
                AudioSettingsBuilder::default().disabled(true),
                ContainerSettingsBuilder::default(),
                &path,
            )
            .context("starting the video encoder")?;
            Ok(Self { encoder: Some(encoder), crop })
        }

        fn on_frame_arrived(&mut self, frame: &mut Frame, _: InternalCaptureControl) -> Result<()> {
            let c = self.crop;
            let timestamp = frame.timestamp().Duration;
            let mut buffer = frame.buffer_crop(c.x, c.y, c.x + c.width, c.y + c.height)?;
            let pixels = buffer.as_nopadding_buffer()?;
            if let Some(encoder) = &mut self.encoder {
                encoder.send_frame_buffer(pixels, timestamp)?;
            }
            Ok(())
        }
    }

    pub struct Session {
        control: CaptureControl<Recorder, anyhow::Error>,
    }

    impl Session {
        pub fn start(origin: (i32, i32), crop: PixelRect, path: PathBuf) -> Result<Self> {
            // SAFETY: plain Win32 call; the point is passed by value.
            let monitor = unsafe {
                MonitorFromPoint(
                    POINT { x: origin.0 + 1, y: origin.1 + 1 },
                    MONITOR_DEFAULTTONEAREST,
                )
            };
            let monitor = Monitor::from_raw_hmonitor(monitor.0);
            let start = |border| {
                Recorder::start_free_threaded(Settings::new(
                    monitor,
                    CursorCaptureSettings::WithCursor,
                    border,
                    SecondaryWindowSettings::Default,
                    MinimumUpdateIntervalSettings::Default,
                    DirtyRegionSettings::Default,
                    ColorFormat::Bgra8,
                    Flags { crop, path: path.clone() },
                ))
            };
            // Hiding the yellow capture border isn't allowed everywhere; fall back to it.
            let control = start(DrawBorderSettings::WithoutBorder)
                .or_else(|_| start(DrawBorderSettings::Default))
                .map_err(|e| anyhow!("{e}"))?;
            Ok(Self { control })
        }

        /// Stops capturing and finalizes the file.
        /// Even if capturing failed midway, the encoder is still finished, so the frames
        /// recorded so far end up in a playable file.
        pub fn finish(self) -> Result<()> {
            let callback = self.control.callback();
            let stopped = self.control.stop().map_err(|e| anyhow!("{e}"));
            let encoder = callback.lock().encoder.take();
            if let Some(encoder) = encoder {
                encoder.finish().context("finishing the video")?;
            }
            stopped
        }
    }
}

#[cfg(not(windows))]
mod backend {
    use std::path::PathBuf;

    use anyhow::{Result, bail};

    use crate::geometry::PixelRect;

    pub struct Session;

    impl Session {
        pub fn start(_: (i32, i32), _: PixelRect, _: PathBuf) -> Result<Self> {
            bail!("recording is only implemented on Windows")
        }

        pub fn finish(self) -> Result<()> {
            Ok(())
        }
    }
}
