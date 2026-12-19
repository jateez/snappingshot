//! Small shell integrations: opening links and files, Paint, the folder picker, hiding a
//! window from screen capture, and the Windows share sheet.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, Result, bail};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree,
        },
        UI::{
            Shell::{
                FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
                SHCreateItemFromParsingName, SIGDN_FILESYSPATH, ShellExecuteW,
            },
            WindowsAndMessaging::{
                SW_SHOWNORMAL, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// Opens a URL (or `mailto:` etc.) with its default handler. Callers must only pass
/// strings that [`crate::analyze::is_openable`] accepts.
pub fn open_url(url: &str) -> Result<()> {
    if !crate::analyze::is_openable(url) {
        bail!("not a link: {url}");
    }
    shell_open(&HSTRING::from(url.trim()))
}

/// Shows a file selected in Explorer.
pub fn reveal(path: &Path) -> Result<()> {
    Command::new("explorer").arg(format!("/select,{}", path.display())).spawn()?;
    Ok(())
}

fn shell_open(target: &HSTRING) -> Result<()> {
    // SAFETY: all string arguments are valid NUL-terminated wide strings for the call.
    let r = unsafe {
        ShellExecuteW(None, w!("open"), target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    // ShellExecute reports success with a value greater than 32.
    if r.0 as usize <= 32 {
        bail!("Windows could not open {target}");
    }
    Ok(())
}

/// Opens an image in Microsoft Paint.
pub fn open_in_paint(path: &Path) -> Result<()> {
    Command::new("mspaint").arg(path).spawn().context("starting Paint")?;
    Ok(())
}

/// The folder picker. `owner` keeps the dialog above our topmost overlay.
pub fn pick_folder(owner: Option<isize>, start: Option<&Path>) -> Option<PathBuf> {
    // SAFETY: standard COM dialog usage on the UI thread; all interfaces are released on drop
    // and the returned path buffer is freed with CoTaskMemFree.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dialog.SetTitle(w!("Save screenshots to")).ok()?;
        if let Some(start) = start
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                &HSTRING::from(start.as_os_str()),
                None,
            )
        {
            let _ = dialog.SetFolder(&item);
        }
        let owner = owner.map(|h| HWND(h as *mut _));
        dialog.Show(owner).ok()?;
        let item = dialog.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

/// Keeps a window out of screenshots and recordings (the recording control bar).
pub fn exclude_from_capture(hwnd: isize) {
    // SAFETY: plain Win32 call on a window handle owned by this process.
    let _ = unsafe { SetWindowDisplayAffinity(HWND(hwnd as *mut _), WDA_EXCLUDEFROMCAPTURE) };
}

/// Shows the Windows share sheet for an image file.
///
/// The share UI must be attached to a window that stays alive until the user is done, so
/// this runs in its own short-lived `snappingshot share <file>` process (see `main.rs`)
/// that owns a small helper window and pumps messages until sharing completes or is
/// cancelled.
pub fn share_file(path: &Path) -> Result<()> {
    share::run(path)
}

mod share {
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };

    use anyhow::{Context as _, Result};
    use windows::{
        ApplicationModel::DataTransfer::{
            DataRequestedEventArgs, DataTransferManager, TargetApplicationChosenEventArgs,
        },
        Foundation::TypedEventHandler,
        Storage::{IStorageItem, StorageFile},
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::{
                LibraryLoader::GetModuleHandleW,
                WinRT::{RO_INIT_SINGLETHREADED, RoInitialize},
            },
            UI::{
                Shell::IDataTransferManagerInterop,
                WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
                    MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOW, SetForegroundWindow,
                    ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_TOOLWINDOW,
                    WS_POPUP,
                },
            },
        },
        core::{AgileReference, HSTRING, Interface, factory, w},
    };
    use windows_collections::IIterable;

    unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: forwarding the arguments we were given.
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    pub fn run(path: &Path) -> Result<()> {
        let path = std::fs::canonicalize(path).context("finding the file to share")?;
        // `canonicalize` yields a `\\?\` path, which StorageFile rejects.
        let plain = path.to_string_lossy().trim_start_matches(r"\\?\").to_string();

        // SAFETY: Win32/WinRT calls on this thread with valid arguments; the window is
        // destroyed before returning and its class is registered once per process.
        unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let instance = GetModuleHandleW(None)?;
            let class = w!("SnappingshotShare");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            });
            // A tiny window at the cursor: the share sheet anchors to it.
            let mut p = Default::default();
            let _ = GetCursorPos(&mut p);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
                class,
                w!("Share"),
                WS_POPUP,
                p.x,
                p.y,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);

            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(plain))?.join()?;
            let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
            let manager: DataTransferManager = interop.GetForWindow(hwnd)?;

            let done = Arc::new(AtomicBool::new(false));
            // The handler must be Send; an agile reference carries the file across apartments.
            let item = AgileReference::<IStorageItem>::new(&file.cast::<IStorageItem>()?)?;
            let request_token = manager.DataRequested(&TypedEventHandler::<
                DataTransferManager,
                DataRequestedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let data = args.Request()?.Data()?;
                    data.Properties()?.SetTitle(&HSTRING::from("Screenshot"))?;
                    let items: IIterable<IStorageItem> = vec![Some(item.resolve()?)].into();
                    data.SetStorageItemsReadOnly(&items)?;
                }
                Ok(())
            }))?;
            let chosen = done.clone();
            let chosen_token =
                manager.TargetApplicationChosen(&TypedEventHandler::<
                    DataTransferManager,
                    TargetApplicationChosenEventArgs,
                >::new(move |_, _| {
                    chosen.store(true, Ordering::SeqCst);
                    Ok(())
                }))?;

            interop.ShowShareUIForWindow(hwnd)?;

            // Pump messages until a target app is chosen, or give up after a while (the share
            // sheet has no "cancelled" event; closing it just stops sending us messages).
            let started = Instant::now();
            let mut msg = MSG::default();
            while !done.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(300) {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            // Give the target app time to read the file before we exit.
            if done.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(3));
            }
            let _ = manager.RemoveDataRequested(request_token);
            let _ = manager.RemoveTargetApplicationChosen(chosen_token);
            let _ = DestroyWindow(hwnd);
        }
        Ok(())
    }
}
