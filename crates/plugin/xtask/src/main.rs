//! Bundler entry point, run from `crates/plugin`:
//!   `cargo xtask bundle vxt-plugin --release`            host target only
//!   `cargo xtask bundle-universal vxt-plugin --release`  macOS, x86_64 + aarch64 lipo'd
//!
//! `nih_plug_xtask::main` finds the workspace root by walking up to the outermost `Cargo.toml`,
//! which is the main emu workspace above this crate. This crate is its own workspace, so the
//! build and bundle steps are called directly from its folder instead.

use std::path::Path;

const PACKAGE: &str = "vxt-plugin";

fn main() -> nih_plug_xtask::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in crates/plugin/xtask");
    std::env::set_current_dir(root)?;
    let mut argv = std::env::args().skip(1);
    let command = argv.next().unwrap_or_default();
    let release = std::env::args().any(|a| a == "--release");
    let args: Vec<String> = if release { vec!["--release".into()] } else { Vec::new() };
    let packages = [PACKAGE.to_string()];
    match command.as_str() {
        "bundle" => {
            nih_plug_xtask::build(&packages, &args)?;
            nih_plug_xtask::bundle(Path::new("target"), PACKAGE, &args, false)?;
        }
        "bundle-universal" => {
            // Each slice is built with an explicit --target so that `bundle` can lipo the two
            // binaries together from target/<triple>/<profile>.
            for triple in ["x86_64-apple-darwin", "aarch64-apple-darwin"] {
                let mut slice_args = args.clone();
                slice_args.push(format!("--target={triple}"));
                nih_plug_xtask::build(&packages, &slice_args)?;
            }
            nih_plug_xtask::bundle(Path::new("target"), PACKAGE, &args, true)?;
        }
        other => {
            eprintln!("unknown command '{other}'; expected 'bundle' or 'bundle-universal'");
            std::process::exit(2);
        }
    }
    Ok(())
}
