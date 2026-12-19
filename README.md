# Snappingshot

A minimalist, fast screen snipping tool for Windows, built with Rust and [GPUI](https://gpui.rs).

- **Capture:** region, freeform, window or full screen, optionally after a delay. Or record the area to MP4.
- **Highlight:** boxes, circles, arrows, lines, pen, highlighter, text and emoji stickers, with fill, shadow and colours. With **Spotlight** on (the default), everything outside your boxes and circles is dimmed.
- **Redact:** black or white bars, blur, and one-key redaction of emails and phone numbers (found by Windows' built-in text recognition). Redaction is always removable, and can run automatically on every snip.
- **Read the screen:** copy text, read QR codes, pick colours with a magnifier, trim plain borders.
- **Send:** copy (always), save PNG (or auto-save to a folder you choose), pin on top, edit in Paint, share.
- **Mouse or keyboard:** the mouse and toolbar do everything. Keyboard shortcuts are optional and use vim motions (`hjkl`, counts, `gg`/`G`, `0`/`$`, `v`/`o`, `u`/`ctrl-r`, `dd`, `y`).
- **Win+Shift+S:** one click (or `snappingshot install`) makes it replace the Windows Snipping Tool.

The toolbar keeps only the everyday tools. Everything else is in **⋯ More** (`M`), where each item also shows its key. Every toolbar button has a tooltip with its name and key, and `?` lists all keys.

## Use

| | Mouse | Keyboard |
|---|---|---|
| Capture mode: region / freeform / window / full screen | first toolbar button, or More | `m` cycles; remembered for next time |
| Select region | drag | `s`, then `v` … move … `v` |
| Freeform | draw the outline (freeform mode) | — |
| Select window (window mode) | hover + click | move the cursor over it, `v` / `space` |
| Full screen | full-screen mode | `ctrl-a`, or just press `enter` |
| Capture again after a delay | More → Again in 3 / 5 / 10 s | `W`, `5W`, `10W` |
| Start in a mode / delay | — | `snappingshot --region` / `--freeform` / `--window` / `--screen`, `--delay 5` |
| Box / circle | toolbar | `r` / `c` (Shift = square / circle) |
| Arrow / line | toolbar / More | `a` / `A` (Shift snaps to 15°; shows length and angle) |
| Pen / highlighter | toolbar / More | `p` / `P` |
| Text | toolbar, click, type, `esc` or click away | `i`, `space`, type (`shift-enter` = new line) |
| Sticker | More (pick an emoji) | `n` (press again for the next emoji), `space` places |
| Black / white bar, blur | toolbar / More | `x` / `X` / `z` |
| Eraser | More, click or drag over shapes | `E` |
| Colour picker + magnifier | More, click to copy `#RRGGBB` and draw in it | `C`; `Z` toggles the magnifier |
| Colour / fill / shadow | swatches / More | `tab` / `F` / `S` |
| Spotlight dim on/off | toolbar | `f` |
| Width / size | `−` `+` | `[` `]` |
| Resize the selection | drag its handles | — |
| Move cursor | — | `hjkl` / arrows (Shift = ×10), `w b { }` (50px), `0 $ gg G`, `ctrl-d/u`, counts like `25l` |
| Undo / redo | toolbar | `u` / `ctrl-r` (or `ctrl-z` / `ctrl-y`), `dd` deletes the last shape |
| Copy text (OCR) | More | `Y` |
| Redact emails & phone numbers | More | `D`; press `D` again to show them |
| Auto-redact every snip on / off | `?` panel or More | `ctrl-shift-d` |
| Read QR code (copy / open link) | More | `Q` |
| Trim plain borders | More | `B` |
| Record video | More → Record video, then Stop | `R`, then `esc` |
| Copy and close | Copy | `enter`, `y`, `ctrl-c` |
| Save PNG and copy | Save | `ctrl-s` |
| Pin on top / Paint / share | More | `ctrl-p` / `ctrl-e` / `ctrl-shift-s` |
| Cancel | ✕ | `esc`, `q` |
| Help and settings | `?` | `?`, `F1` |
| Theme / font | `?` panel | `t` / `T` |

**Pinned snips:** drag to move. Double-click, right-click or `esc` closes; `ctrl-c` copies again.

**Recordings:** H.264 MP4 of the selected area, video only, saved to `Videos\Screen Recordings`; the folder opens when you stop. The control bar is hidden from the capture, so it never appears in the video.

## Settings

The `?` panel has theme, font, **Auto-save** (also save a PNG on every copy), the save folder (click to choose), **Auto-redact** and the Win+Shift+S switch. They're saved to `%APPDATA%\Snappingshot\config`:

```text
theme = everforest-dark
font = Lilex Nerd Font Mono
mode = region
auto_save = false
auto_redact = false
save_dir = D:\Shots
```

Themes and fonts affect the UI only, never the exported image. Built-in themes: **Gruvbox Dark** (default), Gruvbox Light, Gruvbox Material, Everforest Dark, Everforest Light, Catppuccin Mocha, Tokyo Night and Slate. The font cycle is IBM Plex Sans (Zed's UI font, the default), Lilex Nerd Font Mono, Inter, Cascadia Code and the system UI font; `font` can be any installed family.

**Auto-redact** runs once each time you pick an area. Picking a different area redoes it; undoing or pressing `D` removes the bars and they stay removed.

## Build (Windows)

The source can live in WSL, but build with the **Windows** toolchain. A Linux build under WSLg can't see the Windows desktop, and plain `cargo run` inside WSL fails anyway (`libpipewire-0.3 was not found`).

From a **WSL shell**, use the wrapper. It runs Windows `cargo.exe` and keeps build output on the local Windows disk:

```bash
./win.sh run --release
./win.sh test --release
```

From **PowerShell**:

```powershell
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\cargo-targets\snappingshot"
cargo run                       # debug
cargo build --release           # target\release\snappingshot.exe
```

## CI and releases

GitHub Actions (`.github/workflows/`):

- **CI** runs on every push to `main` and every pull request: `cargo fmt --check` (Linux), then clippy with warnings as errors, the tests and an x64 release build (Windows), plus an ARM64 compile check. The x64 exe is attached to the run as an artifact for 14 days.
- **Release** runs when a version tag is pushed. It checks the tag matches `version` in `Cargo.toml`, tests, builds for **x64** and **ARM64**, and publishes a GitHub Release with notes generated from the commits:

  | File | What |
  |---|---|
  | `Snappingshot-x64.exe` | most Windows PCs (Intel / AMD) |
  | `Snappingshot-arm64.exe` | Windows on ARM (Snapdragon laptops, Surface Pro X / 11) |
  | `Snappingshot-<arch>.zip` | the same exe with the README and licences |
  | `SHA256SUMS.txt` | checksums of all of the above |

  The exe is self-contained: download it, run it, and use the `?` panel (or `Snappingshot.exe install`) to install. Running the Release workflow by hand from the Actions tab builds everything without publishing, as a dry run.

  To release:

  ```bash
  # after bumping version in Cargo.toml to 0.2.0 and committing
  git tag v0.2.0
  git push origin main v0.2.0
  ```

- **Dependabot** opens one grouped PR a week for Cargo and Actions updates; CI checks it like any other PR.

## Install

Use the **Win + Shift + S** chip in the `?` panel, or:

```bash
./win.sh run --release -- install      # from WSL
```

Install is per-user and needs no admin rights. It:

- copies the exe to `%LOCALAPPDATA%\Programs\Snappingshot\Snappingshot.exe`, so it no longer depends on the build folder,
- adds **Snappingshot** to the Start Menu (it shows up in Windows search),
- starts the background listener at login, so Win+Shift+S opens Snappingshot instead of Snipping Tool.

Running `install` again upgrades in place: it stops the old listener, copies the new exe and starts it. `uninstall` reverses everything.

## App icon

`assets/icon.svg` (detailed, used for 32px and up) and `assets/icon-small.svg` (simplified, for 16–24px) mix Gruvbox and Everforest: yellow crop corners, a green spotlight ring and a beige redaction bar. Regenerate `assets/app.ico` after editing either file:

```powershell
cargo run --example gen_icon
```

`build.rs` embeds the `.ico` into the executable.

## Performance

Measured on the release build at 1920×1080:

| | |
|---|---|
| Launch to first frame | ~200–270 ms (capture runs in parallel with GPUI start-up) |
| Overlay memory | ~58–70 MB private (the 8 MB screenshot, sprites, GPU/DirectWrite baseline); freed on exit |
| Idle rendering | none: 3 frames at start-up, then redraws only on input |
| Daemon | ~2 MB private, 0 CPU while waiting |

Set `SNAPPINGSHOT_TRACE=1` to print a timeline (capture, GPUI start-up, window creation, each render) to stderr.

## Design

- **One process per capture.** The screen is captured *before* any window exists, edited in a borderless topmost overlay, delivered, and then the process exits. No state survives between captures, so nothing can leak over time. The `daemon` only waits for a key press: no UI, no images, constant memory. GPUI runs in explicit-quit mode, because work continues after the overlay closes (export, pin, recording).
- **One full-size image buffer.** The capture is converted to BGRA in place and moved into `gpui::RenderImage`. Export, OCR, QR and blur read from that same buffer.
- **Sprites, rendered once.** Each committed shape is rasterized a single time (tiny-skia for vectors, DirectWrite for text and colour emoji) into a small straight-alpha sprite (`render.rs`). The GPU preview draws the sprites as images and the export blends the same pixels, so what you see is exactly what you get, and redraws cost the same however many shapes there are. Sprite textures are released as soon as a shape is undone or erased (redo keeps its pixels), and all of them when the overlay closes.
- **Image-space model.** All shapes are stored in physical-pixel coordinates (`model.rs`). The view divides by the scale factor only when painting, so exports are exact at any DPI.
- **Removable redaction.** Automatic redaction adds ordinary bar shapes tagged as automatic, in one undo step, so they can be erased, undone or removed together with `D`.
- **Off the main thread.** OCR, QR decoding, compositing, the clipboard write and PNG encoding run on GPUI's background executor. Recording streams cropped frames straight into the encoder, so memory stays flat however long it runs.
- **Testable core.** `geometry`, `mask`, `model`, `vim`, `analyze`, `render` and `export` don't depend on GPUI and are unit-tested.

| Module | Role |
|---|---|
| `main.rs` | CLI and process model |
| `capture.rs` | xcap capture of the monitor under the cursor, plus its window list |
| `overlay.rs` | GPUI view: painting, mouse, toolbar, More / help panels, actions and keybindings |
| `vim.rs` | count + operator state machine for the optional vim layer |
| `model.rs` | editor state, tools, shapes, history |
| `render.rs` | shape → sprite rasterizer (vectors, text, emoji, blur, shadow) |
| `mask.rs` | spotlight geometry |
| `export.rs` | CPU compositor, clipboard, PNG |
| `analyze.rs` | email/phone detection, border trimming, QR decoding |
| `pin.rs` | the pin-on-top window |
| `record.rs` | screen recording and its control bar |
| `platform/` | Win32/WinRT: DPI, focus, window list, OCR, DirectWrite, folder picker, share, Paint, hotkey daemon, install |
| `icons.rs` | embedded SVG icons (static asset source) and the tooltip view |
| `theme.rs` | UI themes, fonts and the settings file |
| `trace.rs` | opt-in timing trace |

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
