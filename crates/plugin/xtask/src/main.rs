//! Bundler entry point: `cargo xtask bundle vxt-plugin --release`, run from `crates/plugin`.
//!
//! `nih_plug_xtask::main` finds the workspace root by walking up to the outermost `Cargo.toml`,
//! which is the main emu workspace above this crate. This crate is its own workspace, so the
//! build and bundle steps are called directly from its folder instead.

use std::path::Path;

fn main() -> nih_plug_xtask::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in crates/plugin/xtask");
    std::env::set_current_dir(root)?;
    let release = std::env::args().any(|a| a == "--release");
    let args: Vec<String> = if release { vec!["--release".into()] } else { Vec::new() };
    nih_plug_xtask::build(&["vxt-plugin".to_string()], &args)?;
    nih_plug_xtask::bundle(Path::new("target"), "vxt-plugin", &args, false)?;
    Ok(())
}
