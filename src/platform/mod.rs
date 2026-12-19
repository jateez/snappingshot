//! The small amount of OS-specific glue that GPUI and xcap don't cover.

#[cfg(windows)]
mod dwrite;
#[cfg(windows)]
mod ocr;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use dwrite::render_text;
#[cfg(windows)]
pub use ocr::recognize;
#[cfg(windows)]
pub use shell::{exclude_from_capture, open_in_paint, open_url, pick_folder, reveal, share_file};
#[cfg(windows)]
pub use windows::{
    APP_NAME, attach_parent_console, cursor_position, force_foreground, init_process, install,
    installed_exe, is_default_shortcut, local_timestamp, run_hotkey_daemon, set_default_shortcut,
    uninstall, visible_windows,
};

#[cfg(not(windows))]
mod fallback {
    use std::path::{Path, PathBuf};

    use anyhow::{Result, bail};

    pub const APP_NAME: &str = "Snappingshot";

    pub fn render_text(_: &str, _: &str, _: f32, _: u32) -> Option<(u32, u32, Vec<u8>)> {
        None
    }

    pub fn recognize(_: &[u8], _: u32, _: u32) -> Result<Vec<Vec<crate::analyze::OcrWord>>> {
        bail!("text recognition is only implemented on Windows")
    }

    pub fn open_url(_: &str) -> Result<()> {
        bail!("not supported on this platform")
    }

    pub fn reveal(_: &Path) -> Result<()> {
        bail!("not supported on this platform")
    }

    pub fn open_in_paint(_: &Path) -> Result<()> {
        bail!("Paint is only available on Windows")
    }

    pub fn pick_folder(_: Option<isize>, _: Option<&Path>) -> Option<PathBuf> {
        None
    }

    pub fn exclude_from_capture(_: isize) {}

    pub fn force_foreground(_: isize) {}

    pub fn share_file(_: &Path) -> Result<()> {
        bail!("sharing is only implemented on Windows")
    }

    pub fn init_process() {}

    pub fn attach_parent_console() {}

    pub fn cursor_position() -> Option<(i32, i32)> {
        None
    }

    pub fn visible_windows() -> Vec<(i32, i32, i32, i32)> {
        Vec::new()
    }

    /// Seconds since the Unix epoch; good enough as a unique, sortable file name.
    pub fn local_timestamp() -> String {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        secs.to_string()
    }

    pub fn is_default_shortcut() -> bool {
        false
    }

    pub fn set_default_shortcut(_enable: bool) -> Result<()> {
        bail!("installing is only supported on Windows")
    }

    pub fn install() -> Result<PathBuf> {
        bail!("installing is only supported on Windows")
    }

    pub fn uninstall() -> Result<bool> {
        bail!("installing is only supported on Windows")
    }

    pub fn installed_exe() -> Result<PathBuf> {
        bail!("installing is only supported on Windows")
    }

    pub fn run_hotkey_daemon() -> Result<()> {
        bail!(
            "the hotkey daemon is only implemented on Windows; bind `snappingshot` to a key in \
             your desktop environment instead"
        )
    }
}
#[cfg(not(windows))]
pub use fallback::*;
