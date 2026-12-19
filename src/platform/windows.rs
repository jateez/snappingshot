//! Win32 glue: DPI awareness, cursor position, local time, and the background daemon that
//! takes over Win+Shift+S.

use std::{
    os::windows::{
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

use anyhow::{Context as _, Result, bail};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, GetLastError, LPARAM, LRESULT, POINT, SYSTEMTIME, WAIT_ABANDONED,
        WAIT_OBJECT_0, WPARAM,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
            RegSetKeyValueW,
        },
        SystemInformation::GetLocalTime,
        Threading::{
            CREATE_NEW_PROCESS_GROUP, CreateEventW, CreateMutexW, DETACHED_PROCESS,
            EVENT_MODIFY_STATE, GetCurrentThreadId, INFINITE, OpenEventW, ResetEvent, SetEvent,
            WaitForSingleObject,
        },
    },
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, CallNextHookEx, GetCursorPos, HHOOK,
            KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MsgWaitForMultipleObjects, PM_REMOVE,
            PeekMessageW, PostThreadMessageW, QS_ALLINPUT, SetWindowsHookExW, UnhookWindowsHookEx,
            WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
        },
    },
};

/// Must run before anything queries monitor geometry, so that cursor, xcap and GPUI all
/// agree on physical pixels. Failure means awareness was already set (e.g. by a manifest),
/// which is fine.
pub fn init_process() {
    // SAFETY: plain Win32 call with a predefined pseudo-handle constant.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Release builds use the GUI subsystem (no console flashes up on capture); for CLI
/// subcommands, reuse the terminal we were started from so their output is visible.
pub fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: plain Win32 call; failure (no parent console) is harmless.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Cursor position in physical virtual-desktop pixels.
pub fn cursor_position() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` is a valid, writable POINT for the duration of the call.
    let ok = unsafe { GetCursorPos(&mut p) } != 0;
    ok.then_some((p.x, p.y))
}

/// Brings `hwnd` to the front with keyboard focus.
///
/// Windows only lets the process that owns the foreground take it, so a process started in
/// the background (a hotkey, a script, a delayed capture) would show the overlay without
/// keys reaching it. Briefly joining the foreground thread's input queue is the documented
/// way to inherit that right; it is detached again right away.
pub fn force_foreground(hwnd: isize) {
    use windows_sys::Win32::{
        Foundation::HWND,
        System::Threading::AttachThreadInput,
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::{
                BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId,
                SetForegroundWindow,
            },
        },
    };
    let hwnd = hwnd as HWND;
    // SAFETY: plain Win32 calls with valid handles; thread input is detached before return.
    unsafe {
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let theirs = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, ptr::null_mut()) };
        let attached = theirs != 0 && theirs != me && AttachThreadInput(me, theirs, 1) != 0;
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        if attached {
            AttachThreadInput(me, theirs, 0);
        }
    }
}

/// Visible top-level windows as `(left, top, right, bottom)` in physical virtual-desktop
/// pixels, topmost first. Called before our overlay exists, so it never lists itself.
///
/// Uses the DWM frame bounds (the visible edge, without the invisible resize border) and
/// skips minimized, cloaked (other virtual desktops, suspended UWP) and click-through windows.
pub fn visible_windows() -> Vec<(i32, i32, i32, i32)> {
    use windows_sys::Win32::{
        Foundation::{HWND, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible,
            WS_EX_TRANSPARENT,
        },
    };

    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `out` is the `&mut Vec` passed to EnumWindows below, which outlives the
        // enumeration; EnumWindows calls us synchronously on the same thread.
        let out = unsafe { &mut *(out as *mut Vec<(i32, i32, i32, i32)>) };
        // SAFETY: plain Win32 queries on a window handle supplied by EnumWindows; the out
        // pointers reference live locals of the right size.
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1;
            }
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0 {
                return 1;
            }
            let mut cloaked = 0u32;
            let hr = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            if hr >= 0 && cloaked != 0 {
                return 1;
            }
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let hr = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut r).cast(),
                size_of::<RECT>() as u32,
            );
            if hr < 0 && GetWindowRect(hwnd, &mut r) == 0 {
                return 1;
            }
            if r.right - r.left > 1 && r.bottom - r.top > 1 {
                out.push((r.left, r.top, r.right, r.bottom));
            }
        }
        1
    }

    let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
    // SAFETY: `visit` only dereferences the pointer to `out`, which lives across the call.
    unsafe { EnumWindows(Some(visit), (&raw mut out) as LPARAM) };
    out
}

/// `YYYYMMDD-HHMMSS` in local time.
pub fn local_timestamp() -> String {
    // SAFETY: SYSTEMTIME is plain old data; all-zero is a valid bit pattern.
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: `t` is a valid, writable SYSTEMTIME.
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

// ---- default-shortcut registration ---------------------------------------------------------

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The user-facing product name.
pub const APP_NAME: &str = "Snappingshot";
const RUN_VALUE: &str = APP_NAME;
const DAEMON_MUTEX: &str = r"Local\snappingshot-daemon";
const DAEMON_STOP_EVENT: &str = r"Local\snappingshot-daemon-stop";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// `%LOCALAPPDATA%\Programs\Snappingshot\Snappingshot.exe`: the standard per-user install
/// location (no admin rights), independent of wherever the build output lives.
pub fn installed_exe() -> Result<PathBuf> {
    let base = dirs::data_local_dir().context("locating %LOCALAPPDATA%")?;
    Ok(base.join("Programs").join(APP_NAME).join(format!("{APP_NAME}.exe")))
}

/// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Snappingshot.lnk`
fn start_menu_shortcut() -> Result<PathBuf> {
    let base = dirs::data_dir().context("locating %APPDATA%")?;
    Ok(base.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{APP_NAME}.lnk")))
}

fn daemon_command_line() -> Result<String> {
    Ok(format!("\"{}\" daemon", installed_exe()?.display()))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Retries while a just-stopped daemon still holds the file open.
fn with_retries<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut attempt = 0;
    loop {
        match f() {
            Err(e) if attempt < 30 => {
                let _ = e;
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            r => return r,
        }
    }
}

fn create_shortcut(lnk: &Path, target: &Path) -> Result<()> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{HSTRING, Interface},
    };

    if let Some(dir) = lnk.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // SAFETY: COM calls on this thread with valid interface pointers and HSTRING arguments
    // that outlive each call; initialization is balanced only if we performed it.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let target_h = HSTRING::from(target);
            link.SetPath(&target_h)?;
            link.SetIconLocation(&target_h, 0)?;
            link.SetDescription(&HSTRING::from("Minimalist screen snipping"))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir))?;
            }
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk), true)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result.context("creating the Start Menu shortcut")
    }
}

/// Whether the installed copy is registered to start at login and own Win+Shift+S.
pub fn is_default_shortcut() -> bool {
    let Ok(expected) = daemon_command_line() else { return false };
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    // SAFETY: valid NUL-terminated strings; `buf`/`len` describe a writable buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if status != 0 {
        return false;
    }
    let chars = (len as usize / 2).saturating_sub(1).min(buf.len());
    String::from_utf16_lossy(&buf[..chars]).eq_ignore_ascii_case(&expected)
}

/// Installs (copy to `%LOCALAPPDATA%\Programs`, Start Menu shortcut, start at login, take
/// over Win+Shift+S, start the daemon now) or uninstalls. Per-user; no admin rights.
pub fn set_default_shortcut(enable: bool) -> Result<()> {
    if enable { install().map(|_| ()) } else { uninstall().map(|_| ()) }
}

/// Returns the installed executable's path.
pub fn install() -> Result<PathBuf> {
    let current = std::env::current_exe().context("locating our own executable")?;
    let installed = installed_exe()?;

    // A running daemon (possibly an older installed copy) holds the file open.
    stop_running_daemon();
    if !same_file(&current, &installed) {
        if let Some(dir) = installed.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        with_retries(|| std::fs::copy(&current, &installed))
            .with_context(|| format!("copying to {}", installed.display()))?;
    }
    create_shortcut(&start_menu_shortcut()?, &installed)?;
    register_startup(true)?;
    // Give the old daemon a moment to release its single-instance mutex.
    std::thread::sleep(std::time::Duration::from_millis(200));
    // Null stdio: inheriting our handles would keep the caller's pipe open for as long as
    // the daemon lives, hanging scripts like `snappingshot install | tee log`.
    Command::new(&installed)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .context("starting the background daemon")?;
    Ok(installed)
}

/// Returns `true` if the installed files were removed too (they can't be while running
/// from the installed copy itself).
pub fn uninstall() -> Result<bool> {
    register_startup(false)?;
    stop_running_daemon();
    if let Ok(lnk) = start_menu_shortcut() {
        let _ = std::fs::remove_file(lnk);
    }
    let installed = installed_exe()?;
    let current = std::env::current_exe().unwrap_or_default();
    if !installed.exists() {
        return Ok(true);
    }
    if same_file(&current, &installed) {
        return Ok(false);
    }
    with_retries(|| std::fs::remove_file(&installed))
        .with_context(|| format!("removing {}", installed.display()))?;
    if let Some(dir) = installed.parent() {
        let _ = std::fs::remove_dir(dir); // only if empty
    }
    Ok(true)
}

fn register_startup(enable: bool) -> Result<()> {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    if enable {
        let data = wide(&daemon_command_line()?);
        // SAFETY: valid NUL-terminated strings; `data` is REG_SZ including the terminator.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        if status != 0 {
            bail!("writing the startup entry failed (error {status})");
        }
    } else {
        // SAFETY: valid NUL-terminated strings.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        const ERROR_FILE_NOT_FOUND: u32 = 2;
        if status != 0 && status != ERROR_FILE_NOT_FOUND {
            bail!("removing the startup entry failed (error {status})");
        }
    }
    Ok(())
}

fn stop_running_daemon() {
    let name = wide(DAEMON_STOP_EVENT);
    // SAFETY: valid NUL-terminated name; a null result just means no daemon is running.
    let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if !h.is_null() {
        // SAFETY: `h` is a valid event handle we own from here on.
        let h = unsafe { OwnedHandle::from_raw_handle(h) };
        // SAFETY: valid event handle.
        unsafe { SetEvent(std::os::windows::io::AsRawHandle::as_raw_handle(&h)) };
    }
}

// ---- the daemon ----------------------------------------------------------------------------

/// Posted by the keyboard hook to the daemon thread.
const WM_CAPTURE: u32 = WM_APP + 1;
const VK_S: u32 = b'S' as u32;
/// An unassigned virtual key, injected so releasing Win doesn't open the Start menu.
const VK_UNASSIGNED: u16 = 0xE8;

static DAEMON_THREAD: AtomicU32 = AtomicU32::new(0);
/// True between a swallowed Win+Shift+S key-down and the matching S key-up.
static SWALLOWING: AtomicBool = AtomicBool::new(false);

fn key_down(vk: u16) -> bool {
    // SAFETY: plain Win32 call.
    (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
}

fn inject_unassigned_key() {
    let input = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_UNASSIGNED,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [input(0), input(KEYEVENTF_KEYUP)];
    // SAFETY: `inputs` is a valid array of INPUT structures of the stated size.
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}

/// Low-level keyboard hook. Must return quickly: it only flags state and posts a message.
unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    const HC_ACTION: i32 = 0;
    if code == HC_ACTION {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points to a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if info.vkCode == VK_S && info.flags & LLKHF_INJECTED == 0 {
            match wparam as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN
                    if (key_down(VK_LWIN) || key_down(VK_RWIN))
                        && key_down(VK_SHIFT)
                        && !key_down(VK_CONTROL)
                        && !key_down(VK_MENU) =>
                {
                    // Auto-repeat key-downs are swallowed too, but trigger only once.
                    if !SWALLOWING.swap(true, Ordering::Relaxed) {
                        inject_unassigned_key();
                        // SAFETY: plain Win32 call; a stale thread id simply fails.
                        unsafe {
                            PostThreadMessageW(
                                DAEMON_THREAD.load(Ordering::Relaxed),
                                WM_CAPTURE,
                                0,
                                0,
                            )
                        };
                    }
                    return 1;
                }
                WM_KEYUP | WM_SYSKEYUP if SWALLOWING.swap(false, Ordering::Relaxed) => return 1,
                _ => {}
            }
        }
    }
    // SAFETY: forwarding the unmodified arguments to the next hook.
    unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}

struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a hook handle we installed and haven't removed.
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

fn owned(h: windows_sys::Win32::Foundation::HANDLE, what: &str) -> Result<OwnedHandle> {
    if h.is_null() {
        bail!("{what} failed: {}", std::io::Error::last_os_error());
    }
    // SAFETY: `h` is a valid handle returned to us, and ownership moves into OwnedHandle.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Takes over Win+Shift+S and starts a fresh capture process for each press.
///
/// The daemon does no UI work and holds no images, so its footprint stays flat no matter
/// how long it runs; each capture's memory goes away with its process.
pub fn run_hotkey_daemon() -> Result<()> {
    use std::os::windows::io::AsRawHandle;

    let exe = std::env::current_exe().context("locating our own executable")?;

    let mutex_name = wide(DAEMON_MUTEX);
    // We *own* the single-instance mutex, so a successor (e.g. right after `install`) can
    // wait for us to exit: an abandoned mutex is acquired.
    // SAFETY: valid NUL-terminated name, default security, request initial ownership.
    let mutex =
        owned(unsafe { CreateMutexW(ptr::null(), 1, mutex_name.as_ptr()) }, "CreateMutexW")?;
    // SAFETY: plain Win32 call, read immediately after CreateMutexW.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: valid mutex handle.
        let r = unsafe { WaitForSingleObject(mutex.as_raw_handle(), 3_000) };
        if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
            return Ok(()); // another daemon is running and staying
        }
    }
    let event_name = wide(DAEMON_STOP_EVENT);
    // SAFETY: valid NUL-terminated name; manual-reset, initially unsignalled.
    let stop =
        owned(unsafe { CreateEventW(ptr::null(), 1, 0, event_name.as_ptr()) }, "CreateEventW")?;
    // The event may be one a predecessor was told to stop with; clear it before waiting.
    // SAFETY: valid event handle.
    unsafe { ResetEvent(stop.as_raw_handle()) };

    // SAFETY: plain Win32 call.
    DAEMON_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    // SAFETY: `keyboard_hook` has the HOOKPROC signature; the module handle is our own exe.
    let hook = unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), GetModuleHandleW(ptr::null()), 0)
    };
    if hook.is_null() {
        bail!("installing the keyboard hook failed: {}", std::io::Error::last_os_error());
    }
    let _hook = Hook(hook);
    eprintln!("{APP_NAME}: Win+Shift+S now opens {APP_NAME}");

    let mut child: Option<Child> = None;
    // SAFETY: MSG is plain old data; all-zero is a valid bit pattern.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    let stop_raw = stop.as_raw_handle();
    loop {
        // Wakes for the stop event or for any message (the hook needs us to pump).
        // SAFETY: one valid handle; infinite wait.
        let r = unsafe { MsgWaitForMultipleObjects(1, &stop_raw, 0, INFINITE, QS_ALLINPUT) };
        if r == 0 {
            return Ok(()); // stop event signalled
        }
        // SAFETY: `msg` is valid and writable.
        while unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            match msg.message {
                WM_QUIT => return Ok(()),
                WM_CAPTURE => launch_capture(&exe, &mut child),
                _ => {}
            }
        }
    }
}

fn launch_capture(exe: &std::path::Path, child: &mut Option<Child>) {
    // Ignore the shortcut while an overlay is already open.
    if let Some(c) = child
        && matches!(c.try_wait(), Ok(None))
    {
        return;
    }
    // Hand our foreground rights to the child, otherwise Windows may open the overlay
    // without keyboard focus.
    // SAFETY: plain Win32 call.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    match Command::new(exe).spawn() {
        Ok(c) => *child = Some(c),
        Err(e) => eprintln!("{APP_NAME}: failed to start capture: {e}"),
    }
}
