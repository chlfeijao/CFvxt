//! Opt-in check on a real V-Synth XT package: a snapshot taken mid-boot must resume exactly.
//!
//! Not a unit test. Run it with:
//!
//! ```text
//! VSYNTH_XT_ZIP=/path/to/VSYNTHXTv202.zip VSYNTH_SNAP_OUT=/path/to/snap.bin \
//!     cargo test --release -p machine xt_package_snapshot -- --ignored --nocapture
//! ```
//!
//! The package is loaded the same way `poc` loads it. The snapshot is written only to
//! `VSYNTH_SNAP_OUT` (default: the system temp directory) and is never placed in the repository.

use std::time::Instant;

use crate::{Machine, Model};

/// Steps before the snapshot is taken.
const STEPS_BEFORE: u64 = 300_000_000;
/// Steps run on both machines after the snapshot.
const STEPS_AFTER: u64 = 100_000_000;

#[test]
#[ignore = "opt-in: set VSYNTH_XT_ZIP to a V-Synth XT package and run with --ignored"]
fn xt_package_snapshot_resumes_exactly() {
    let Some(zip) = std::env::var_os("VSYNTH_XT_ZIP") else {
        panic!("VSYNTH_XT_ZIP is not set");
    };
    let path = std::env::var_os("VSYNTH_SNAP_OUT")
        .map_or_else(|| std::env::temp_dir().join("vsynth-xt-snapshot.bin"), std::path::PathBuf::from);

    let pkg = vsynth_pkg::load(&zip).expect("load package");
    assert!(matches!(pkg.model, vsynth_pkg::Model::VSynthXt), "package is not a V-Synth XT");
    let geo = ssfdc::Geometry::for_logical_size(pkg.disk.len()).expect("SmartMedia geometry");
    let raw_nand = ssfdc::format(
        &pkg.disk,
        geo,
        &ssfdc::FormatOptions { skip_first_physical_block: true, write_cis: true },
    )
    .expect("format internal disk");
    let mut original = Machine::new(pkg.flash, Model::VSynthXt, Some(raw_nand));
    original.board.log_new_io = false;

    original.run(STEPS_BEFORE, None);

    let t_save = Instant::now();
    original.save_state(&path).expect("save snapshot");
    let save_time = t_save.elapsed();
    let size = std::fs::metadata(&path).expect("snapshot metadata").len();

    let t_load = Instant::now();
    let mut restored = Machine::load_state(&path).expect("load snapshot");
    let load_time = t_load.elapsed();

    original.run(STEPS_AFTER, None);
    restored.run(STEPS_AFTER, None);

    assert_eq!(restored.steps, original.steps, "step counts differ");
    assert_eq!(restored.cpu.pc, original.cpu.pc, "PC differs");
    assert_eq!(format!("{:?}", restored.cpu), format!("{:?}", original.cpu), "CPU state differs");
    assert!(restored.board.video.vram() == original.board.video.vram(), "video VRAM differs");
    assert!(restored.board.sdram == original.board.sdram, "SDRAM differs");

    eprintln!("snapshot: {} ({} bytes)", path.display(), size);
    eprintln!("save: {save_time:.2?}, load: {load_time:.2?}");
    eprintln!("resumed at step {}, PC {:08x}: identical after {STEPS_AFTER} more steps", restored.steps, restored.cpu.pc);
}
