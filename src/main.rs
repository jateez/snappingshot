//! Snappingshot — a minimalist screen snipping tool.
//!
//! Process model: one short-lived process per capture. The screen is grabbed before any
//! window exists, the overlay edits it, the result is delivered, and the process exits,
//! so nothing can accumulate across captures. `snappingshot daemon` is a tiny hotkey
//! listener that spawns such a process on demand.

// No console window for the GUI in release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod analyze;
mod capture;
mod export;
mod geometry;
mod icons;
mod mask;
mod model;
mod overlay;
mod pin;
mod platform;
mod record;
mod render;
mod theme;
mod trace;
mod vim;

use anyhow::{Result, bail};

const USAGE: &str = "\
Snappingshot — minimalist screen snipping

USAGE:
    snappingshot [capture] [OPTIONS]
                              capture the monitor under the cursor
        --region              start by dragging a region
        --freeform            start by drawing a freeform outline
        --window              start by picking a window
        --screen              start with the whole screen selected
                              (default: the mode you used last)
        --delay <SECONDS>     wait before capturing, e.g. to open a menu first
    snappingshot install     install for this user: Start Menu entry, starts at login,
                              and Win+Shift+S opens Snappingshot
    snappingshot uninstall    remove all of that; Win+Shift+S goes back to Snipping Tool
    snappingshot daemon       the background Win+Shift+S listener (used by install)
    snappingshot --help       show this help

In the overlay press ? (or F1) for keyboard shortcuts.";

fn main() -> Result<()> {
    trace::init();
    platform::init_process();

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // Capture is the default command, so `snappingshot --window` works too.
    if args.first().is_none_or(|a| a.starts_with("--") && a != "--help") {
        args.insert(0, "capture".into());
    }
    let command = args.first().map_or("capture", String::as_str);
    if command != "capture" {
        platform::attach_parent_console();
    }
    match command {
        "capture" => match CaptureOptions::parse(&args[1..]) {
            Ok(opts) => run_capture(opts),
            Err(e) => {
                platform::attach_parent_console();
                Err(e)
            }
        },
        "daemon" => platform::run_hotkey_daemon(),
        // Internal: the share sheet needs a process that outlives the overlay.
        "share" => match args.get(1) {
            Some(path) => platform::share_file(std::path::Path::new(path)),
            None => bail!("usage: snappingshot share <file>"),
        },
        "install" => {
            let exe = platform::install()?;
            println!("Installed {} to {}", platform::APP_NAME, exe.display());
            println!("  · Start Menu: {}", platform::APP_NAME);
            println!("  · Win+Shift+S opens {} (also after login)", platform::APP_NAME);
            Ok(())
        }
        "uninstall" => {
            let removed = platform::uninstall()?;
            println!("Win+Shift+S is back to the Windows Snipping Tool.");
            if !removed {
                println!(
                    "Delete {} manually once it has exited.",
                    platform::installed_exe()?.display()
                );
            }
            Ok(())
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(())
        }
        other => bail!("unknown argument `{other}`\n\n{USAGE}"),
    }
}

#[derive(Debug, Default, PartialEq)]
struct CaptureOptions {
    mode: Option<model::SnipMode>,
    delay: std::time::Duration,
}

impl CaptureOptions {
    fn parse(args: &[String]) -> Result<Self> {
        use model::SnipMode;
        let mut opts = Self::default();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--region" => opts.mode = Some(SnipMode::Region),
                "--freeform" => opts.mode = Some(SnipMode::Freeform),
                "--window" => opts.mode = Some(SnipMode::Window),
                "--screen" | "--fullscreen" => opts.mode = Some(SnipMode::Screen),
                "--delay" => {
                    let secs: f32 = it
                        .next()
                        .and_then(|s| s.parse().ok())
                        .filter(|s: &f32| s.is_finite() && (0.0..=60.0).contains(s))
                        .ok_or_else(|| anyhow::anyhow!("--delay needs seconds between 0 and 60"))?;
                    opts.delay = std::time::Duration::from_secs_f32(secs);
                }
                other => bail!("unknown argument `{other}`\n\n{USAGE}"),
            }
        }
        Ok(opts)
    }
}

fn run_capture(opts: CaptureOptions) -> Result<()> {
    // Capture on another thread while GPUI initializes; they're independent. The join below
    // happens before any window exists, so the overlay never appears in its own screenshot.
    let capture = std::thread::spawn(move || {
        std::thread::sleep(opts.delay);
        let c = capture::capture_active_monitor();
        trace::mark("captured");
        c
    });
    // Explicit quit: work continues after the overlay closes (export, pin, the recording
    // bar opening), and every path ends with `cx.quit()` itself.
    let app = gpui_platform::application()
        .with_assets(icons::Assets)
        .with_quit_mode(gpui::QuitMode::Explicit);
    trace::mark("gpui platform ready");
    // `run` needs a 'static closure, so a failure is handed back through a shared cell.
    let failure = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = failure.clone();
    app.run(move |cx| {
        trace::mark("app launched");
        match capture.join() {
            Ok(Ok(capture)) => overlay::open(cx, capture, opts.mode),
            Ok(Err(e)) => {
                *slot.borrow_mut() = Some(e);
                cx.quit();
            }
            Err(_) => {
                *slot.borrow_mut() = Some(anyhow::anyhow!("capture thread panicked"));
                cx.quit();
            }
        }
    });
    match failure.take() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::SnipMode;

    fn parse(args: &[&str]) -> Result<CaptureOptions> {
        CaptureOptions::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn capture_options() {
        assert_eq!(parse(&[]).unwrap(), CaptureOptions::default());
        let o = parse(&["--window", "--delay", "3"]).unwrap();
        assert_eq!(o.mode, Some(SnipMode::Window));
        assert_eq!(o.delay, std::time::Duration::from_secs(3));
        assert_eq!(parse(&["--fullscreen"]).unwrap().mode, Some(SnipMode::Screen));
        assert!(parse(&["--delay", "-1"]).is_err());
        assert!(parse(&["--delay"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }
}
