#!/usr/bin/env bash
# Run cargo with the *Windows* toolchain from a WSL shell.
#
# snappingshot is a Windows app: a Linux build under WSLg can't see the Windows desktop
# (and needs PipeWire/X11 dev libraries). This forwards to cargo.exe, keeping build output
# on the local Windows disk, since building over \\wsl.localhost is slow.
#
#   ./win.sh run --release
#   ./win.sh build --release
#   ./win.sh test
set -euo pipefail
cd "$(dirname "$0")"

win_env() { (cd /mnt/c && cmd.exe /c "echo %$1%" 2>/dev/null | tr -d '\r'); }

cargo_exe="${CARGO_EXE:-$(wslpath "$(win_env USERPROFILE)")/.cargo/bin/cargo.exe}"
if [[ ! -x "$cargo_exe" ]]; then
    echo "Windows cargo not found at $cargo_exe (install Rust on Windows, or set CARGO_EXE)" >&2
    exit 1
fi

export CARGO_TARGET_DIR="${SNAPPINGSHOT_TARGET_DIR:-$(win_env LOCALAPPDATA)\\cargo-targets\\snappingshot}"
# Pass these through to the Windows process as-is.
export WSLENV="${WSLENV:+$WSLENV:}CARGO_TARGET_DIR:SNAPPINGSHOT_TRACE"
exec "$cargo_exe" "$@"
