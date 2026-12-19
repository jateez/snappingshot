//! Embeds the application icon into the Windows executable.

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
    if !std::path::Path::new("assets/app.ico").exists() {
        println!("cargo:warning=assets/app.ico missing; run `cargo run --example gen_icon`");
        return;
    }
    embed_resource::compile("assets/app.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("failed to compile assets/app.rc");
}
