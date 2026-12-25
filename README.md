# Snappingshot

Snappingshot is a fast, lightweight screen snipping and annotation tool for Windows built with Rust and [GPUI](https://gpui.rs). It launches in roughly a quarter of a second, grabs your screen before opening an overlay, lets you annotate or redact cleanly, and exits completely when done so nothing lingers in memory.

Every tool works with the mouse and toolbar, and there's an optional Vim-style keyboard layer if you prefer moving selections and drawing without touching the mouse.

## Install

Download the latest release from [GitHub Releases](https://github.com/jateez/snappingshot/releases):

- **Installer (recommended for x64 Windows):** run `Snappingshot-x64-setup.exe`. It installs per-user to `%LOCALAPPDATA%\Programs\Snappingshot` (no admin prompt), adds a Start Menu shortcut for Windows Search, registers in Installed Apps, and optionally sets up `Win+Shift+S` at sign-in.
- **Portable (x64 & ARM64):** download `Snappingshot-x64.exe` or `Snappingshot-arm64.exe` (or the `.zip`). You can run it directly, or turn on the **Win + Shift + S** chip in the `?` panel (or run `Snappingshot.exe install`) to install it per-user and replace the default Windows Snipping Tool. `Snappingshot.exe uninstall` cleanly restores Windows Snipping Tool.

## Highlights

- **Flexible capture:** region, freeform lasso, single window, or full screen—immediately or after a 3/5/10-second delay. You can also record a selected region straight to H.264 MP4 video (the recording controls hide themselves from the capture).
- **Clean annotations & Spotlight:** draw rectangles, ellipses, arrows, lines (with live pixel length & angle readout), pen strokes, highlighter, text, and emoji stickers with configurable fill, stroke width, color, and drop shadow. **Spotlight** mode dims everything outside your boxes and circles to draw attention right where you want it.
- **Smart, reversible redaction:** black/white bars, pixel blur, and one-key automatic redaction of emails and phone numbers using Windows' built-in OCR. Auto-redactions are added as normal removable bars (press `D` or undo anytime) and can run automatically on every snip.
- **Screen utilities built in:** copy text from any region via OCR, decode QR codes (copy or open links directly), inspect pixel colors with a live hex magnifier loupe, and auto-trim plain solid borders.
- **Fast delivery:** copy to clipboard, save PNG (or auto-save every copy to a custom folder), pin a snip on top of other windows, send to Paint, or open the Windows Share sheet.
- **Crisp UI that stays out of the way:** defaults to **Geist Dark** (with **Geist Light**, Gruvbox Dark/Light/Material, Everforest Dark/Light, Catppuccin Mocha, Tokyo Night, and Slate built in). Toolbar and popups clamp cleanly inside the screen and scroll automatically on smaller monitors.

## Shortcuts & Controls

The main toolbar keeps everyday tools front and center; **⋯ More** (`M`) holds the rest alongside their shortcut keys, and `?` (`F1`) shows the full cheat sheet and settings.

| Action | Mouse / Toolbar | Keyboard |
|---|---|---|
| Switch capture mode (region / freeform / window / full screen) | First toolbar button or More | `m` (remembered between snips) |
| Select region / window / full screen | Drag / hover + click / mode | `s`, `v` … move … `v` · `ctrl-a` (full screen) |
| Delayed capture | More → Again in 3 / 5 / 10 s | `W`, `5W`, `10W` |
| CLI capture flags | — | `snappingshot --region \| --freeform \| --window \| --screen --delay 5` |
| Box / circle / arrow / line | Toolbar / More | `r` / `c` / `a` / `A` (`Shift` locks square, circle, or 15° angles) |
| Pen / highlighter / text / sticker | Toolbar / More | `p` / `P` / `i` (`shift-enter` newline) / `n` + `space` |
| Black bar / white bar / blur / eraser | Toolbar / More | `x` / `X` / `z` / `E` |
| Color picker & magnifier loupe | More | `C` (copies `#RRGGBB` & sets color) · `Z` toggles magnifier |
| Color / fill / shadow / Spotlight | Swatches / More / Toolbar | `tab` / `F` / `S` / `f` |
| Stroke / size | `−` / `+` | `[` / `]` |
| Move cursor (Vim layer) | — | `hjkl` / arrows (`Shift` ×10), `w b { }` (50 px), `0 $ gg G`, `ctrl-d/u`, counts like `25l` |
| Undo / redo / delete last shape | Toolbar | `u` / `ctrl-r` (`ctrl-z` / `ctrl-y`), `dd` |
| Copy text (OCR) / Redact / Auto-redact | More / `?` | `Y` / `D` / `ctrl-shift-d` |
| Read QR code / Trim borders / Record MP4 | More | `Q` / `B` / `R` (`esc` stops recording) |
| Copy & close / Save PNG | Copy / Save | `enter`, `y`, `ctrl-c` / `ctrl-s` |
| Pin on top / Open in Paint / Share | More | `ctrl-p` / `ctrl-e` / `ctrl-shift-s` |
| Help & settings / Cycle theme & font | `?` (right-click chips to cycle backward) | `?`, `F1` · `t` / `T` |
| Cancel | `×` | `esc`, `q` |

- **Pinned snips:** drag to reposition; `ctrl-c` copies again; double-click, right-click, or `esc` closes.
- **Screen recordings:** saved as video-only H.264 MP4 files in `Videos\Screen Recordings`, and the folder opens automatically when you stop.

## Settings

Click `?` to adjust theme, font (right-click either chip to step backward), **Auto-save**, save directory, **Auto-redact**, and **Win + Shift + S**. Settings are saved atomically to `%APPDATA%\Snappingshot\config`:

```text
theme = geist-dark
font = IBM Plex Sans
mode = region
auto_save = false
auto_redact = false
save_dir = D:\Shots
```

Themes and fonts only style Snappingshot's own UI—they never alter your captured image.

## Building from Source

Snappingshot uses Win32, Direct3D, DirectWrite, and WinRT OCR, so it must be compiled with the **Windows MSVC** toolchain (even if the source lives in WSL).

From **WSL**:

```bash
./win.sh run --release
./win.sh test --release
```

From **PowerShell**:

```powershell
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\cargo-targets\snappingshot"
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --release --locked
cargo build --release --locked
```

After editing `assets/icon.svg` or `assets/icon-small.svg`, regenerate `assets/app.ico` with `cargo run --example gen_icon`.

## Branching & CI/CD

- **`feature/*`**: development branches. Pull requests into `release` run `CI` (`cargo fmt --check`, `clippy -D warnings`, release tests, x64 build, and ARM64 cross-check).
- **`release` / `release/**`**: builds x64 + ARM64 binaries and the `Snappingshot-x64-setup.exe` Inno Setup installer and publishes/updates a `v<version>-rc` GitHub pre-release with `SHA256SUMS.txt`.
- **`main` + `v*.*.*` tag**: verifies the tag matches `Cargo.toml` and publishes the final GitHub Release.

## Architecture & Performance

Measured on release builds at 1920×1080:

- **~200–270 ms launch to first frame** (screen capture runs in parallel with GPUI startup).
- **One short-lived process per capture:** no background memory accumulation. The `daemon` hotkey listener uses ~2 MB RAM and 0% CPU while idle. Set `SNAPPINGSHOT_TRACE=1` to log startup and render timings.
- **Zero-copy capture & single-pass sprites:** the screenshot converts to BGRA in place; each committed shape is rasterized once into a straight-alpha sprite shared between GPU preview and final PNG export; OCR, QR, blur, clipboard, and PNG encoding all run off the main thread.

| Path | Role |
|---|---|
| `src/main.rs` | CLI entry point and process lifecycle (`capture`, `daemon`, `install`, `uninstall`, `share`) |
| `src/capture.rs` | Monitor capture (`xcap`) and visible window enumeration |
| `src/overlay.rs` | GPUI overlay view, mouse/keyboard handling, toolbar, More/QR/Help panels |
| `src/model.rs`, `src/vim.rs` | Editor state, tools, undo/redo, and optional Vim count/operator layer |
| `src/render.rs`, `src/mask.rs`, `src/export.rs` | Vector/text/emoji/blur sprite rasterizer, spotlight masks, and compositor |
| `src/analyze.rs` | Email/phone detection, plain-border trimming, QR decoding |
| `src/pin.rs`, `src/record.rs` | Pin-on-top window and H.264 MP4 screen recorder |
| `src/platform/` | Win32/WinRT integration (DPI, OCR, DirectWrite, Share, Paint, hotkey daemon, install) |
| `src/theme.rs`, `src/icons.rs`, `src/trace.rs` | Themes, settings, embedded SVG icons, and timing trace |
| `installer/snappingshot.iss` | Per-user Inno Setup 6 Windows installer script |

## License

Dual-licensed under either the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT License](LICENSE-MIT), at your option.
