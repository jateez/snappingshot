//! Embeds the application icon and version info into the Windows executable.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    let target_windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if !target_windows {
        println!(
            "cargo:warning=snappingshot is a Windows app; from WSL use `./win.sh run --release`"
        );
        return;
    }
    // The resource compiler only exists on a Windows host. (rust-analyzer in WSL checks the
    // Windows target from Linux; skip embedding there.)
    if !cfg!(windows) {
        return;
    }
    let manifest_dir = PathBuf::from(env("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("assets/app.ico");
    if !icon.exists() {
        println!("cargo:warning=assets/app.ico missing; run `cargo run --example gen_icon`");
        return;
    }

    let template = std::fs::read_to_string(manifest_dir.join("assets/app.rc"))
        .expect("failed to read assets/app.rc");
    let rc = fill_template(&template, &env("CARGO_PKG_VERSION"), &icon);
    let out = PathBuf::from(env("OUT_DIR")).join("app.rc");
    std::fs::write(&out, rc).expect("failed to write app.rc");

    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_optional()
        .expect("failed to compile assets/app.rc");
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// Substitutes the crate version (as `"1.2.3"` and as the `1,2,3,0` VERSIONINFO form) and the
/// icon's absolute path into the resource script template.
fn fill_template(template: &str, version: &str, icon: &Path) -> String {
    // VERSIONINFO takes four 16-bit numbers; a pre-release suffix (`1.2.3-beta.1`) is dropped.
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    let mut parts: Vec<u16> = numeric
        .split('.')
        .map(|p| p.parse().unwrap_or_else(|_| panic!("unsupported version {version:?}")))
        .collect();
    parts.resize(4, 0);
    let commas = parts.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    // A string literal in an .rc file uses C escaping.
    let icon = icon.display().to_string().replace('\\', "\\\\");

    template
        .replace("@VERSION_COMMAS@", &commas)
        .replace("@VERSION@", version)
        .replace("@ICON@", &icon)
}
