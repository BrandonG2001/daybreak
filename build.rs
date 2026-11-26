//! Build script: embeds the application icon into Windows executables.
//!
//! Cargo runs this before compiling the crate. Linux and macOS executables
//! have no embedded icon resource; there the window icon set in `main.rs`
//! is used instead.

/// Compiles `assets/icon.ico` into a Windows resource when targeting Windows.
///
/// # Errors
///
/// Returns an I/O error if the resource compiler (`rc.exe` from the Windows
/// SDK, or `windres` when cross-compiling) is missing or fails.
fn main() -> std::io::Result<()> {
    // Build-script output lines starting with `cargo:` are instructions to
    // Cargo, not log messages: only rerun when the icon changes.
    println!("cargo:rerun-if-changed=assets/icon.ico");

    // `cfg!(windows)` would describe the build machine; this variable is the
    // *target* OS, which matters when cross-compiling.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.compile()?;
    }
    Ok(())
}
