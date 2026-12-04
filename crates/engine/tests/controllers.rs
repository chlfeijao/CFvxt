//! Controller CC tests: once the System slots carry the plugin's CC numbers, a CC on the controller
//! channel moves the matching matrix source of the current patch.
//!
//! Needs the user's V-Synth XT OS package, which is not in the repository. Set `VSYNTH_XT_ZIP` to
//! its path to run; without it the tests print a skip note and pass. `VSYNTH_XT_CACHE` may name the
//! boot-snapshot cache to use (default: a folder under the system temp directory).

#![allow(clippy::cast_precision_loss, reason = "sample sums are only compared in decibels")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use machine::Machine;
use machine::dsp::DspEngine;
use vxt_engine::controllers::{CHANNEL, Controller, cc, setup_messages};
use vxt_engine::synth_state::{MatrixField, addr_patch_common, dt1_biased, dt1_u7, matrix_pid};
use vxt_engine::{Config, Engine, Status};

/// CPU cycles per second of emulated time.
const CPU_HZ: u64 = machine::dsp::CPU_HZ;

/// Matrix source values (the source list is OFF, CC01–95 with 32 unused, BEND, AFT, +PAD-X, +PAD-Y,
/// PAD-X, PAD-Y, TRIP-R, BEAM-L, BEAM-R, KNOB1, KNOB2, VELO, KEYF).
const SRC_PAD_X: i32 = 100;
const SRC_PAD_Y: i32 = 101;
const SRC_BEAM_L: i32 = 103;
const SRC_BEAM_R: i32 = 104;
const SRC_KNOB1: i32 = 105;
const SRC_KNOB2: i32 = 106;
/// Matrix destination value of the TVA level.
const DEST_TVA_LEVEL: i32 = 65;

/// The boot snapshot for the package, booting through the engine first if the cache lacks it.
fn snapshot() -> Option<PathBuf> {
    let Some(zip) = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from) else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return None;
    };
    let cache = std::env::var_os("VSYNTH_XT_CACHE")
        .map_or_else(|| std::env::temp_dir().join("vxt-controllers-test-cache"), PathBuf::from);
    let hash = vxt_engine::cache::hash_file(&zip).expect("hash package");
    let snap = vxt_engine::cache::snapshot_path(&cache, &hash);
    if !snap.is_file() {
        let engine = Engine::start(Config::new(&zip, &cache)).expect("spawn engine");
        let status = engine.wait_ready(Duration::from_hours(1));
        assert!(matches!(status, Status::Ready { .. }), "boot failed: {status:?}");
    }
    assert!(snap.is_file(), "no boot snapshot at {}", snap.display());
    Some(snap)
}

/// A machine at the play screen, prepared as the engine runs it (JIT compiling on this thread, so
/// the result does not depend on timing).
fn machine(snap: &Path) -> Machine {
    let mut m = Machine::load_state(snap).expect("load boot snapshot");
    m.idle_skip = true;
    m.idle_profile = false;
    m.enable_jit().expect("JIT");
    m.set_jit_async(false).expect("JIT sync");
    m.board.dsp_enabled = true;
    m.board.dsp.set_engine(DspEngine::Native);
    m.board.irl_sources.clear();
    vxt_engine::setup::enable_audio(&mut m, vxt_engine::setup::AUDIO_PERIOD_CYCLES);
    m.board.audio_capture.clear();
    m
}

/// Run for `secs` of emulated time and return the DSP's stereo output.
fn run(m: &mut Machine, secs: f64) -> Vec<[i32; 2]> {
    let end = m.cycles + (secs * CPU_HZ as f64) as u64;
    let mut out = Vec::new();
    while m.cycles < end {
        m.run_cycles((m.cycles + CPU_HZ / 50).min(end));
        out.extend(m.board.dsp.take_capture());
    }
    out
}

/// Send `bytes` to MIDI IN and give the OS a moment to take them (a burst overruns MIDI IN).
fn send(m: &mut Machine, bytes: &[u8]) {
    m.board.soc.serial_rx_push(1, bytes);
    let _ = run(m, 0.04);
}

fn rms(frames: &[[i32; 2]]) -> f64 {
    let sum: f64 = frames.iter().flatten().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / (2.0 * frames.len().max(1) as f64)).sqrt()
}

/// Route matrix slot 0 from `source` to the TVA level at sense -63.
fn route_to_level(m: &mut Machine, source: i32) {
    send(m, &dt1_u7(addr_patch_common(matrix_pid(0, MatrixField::Source)), source as u8));
    send(m, &dt1_u7(addr_patch_common(matrix_pid(0, MatrixField::Dest1)), DEST_TVA_LEVEL as u8));
    send(m, &dt1_biased(addr_patch_common(matrix_pid(0, MatrixField::Sens1)), -63, 64));
}

/// The level change in decibels from `cc(c)` at 0 to `cc(c)` at 127, with a note held.
fn level_change(m: &mut Machine, c: Controller) -> f64 {
    let status = 0xB0 | CHANNEL;
    send(m, &[status, cc(c), 0]);
    let _ = run(m, 0.3);
    let low = rms(&run(m, 0.4));
    send(m, &[status, cc(c), 127]);
    let _ = run(m, 0.3);
    let high = rms(&run(m, 0.4));
    send(m, &[status, cc(c), 0]);
    assert!(low > 1000.0, "the held note is silent (rms {low:.0})");
    20.0 * (high.max(1.0) / low).log10()
}

/// A machine with the controller slots assigned and a note held on the controller channel.
fn prepared(snap: &Path) -> Machine {
    let mut m = machine(snap);
    for msg in setup_messages() {
        send(&mut m, &msg);
    }
    send(&mut m, &[0x90 | CHANNEL, 60, 100]);
    let _ = run(&mut m, 0.5);
    m
}

#[test]
fn firmware_c1_cc_moves_a_knob1_destination() {
    let Some(snap) = snapshot() else { return };
    let mut m = prepared(&snap);
    route_to_level(&mut m, SRC_KNOB1);
    let change = level_change(&mut m, Controller::C1);
    eprintln!("C1 (CC{}) 0 -> 127 with KNOB1 -> TVA level -63: {change:+.1} dB", cc(Controller::C1));
    assert!(change <= -6.0, "C1 did not lower the level through KNOB1: {change:+.1} dB");
}

#[test]
fn firmware_every_controller_moves_its_sources() {
    let Some(snap) = snapshot() else { return };
    let mut m = prepared(&snap);
    let cases = [
        (SRC_KNOB1, Controller::C1),
        (SRC_KNOB2, Controller::C2),
        (SRC_PAD_X, Controller::PadX),
        (SRC_PAD_Y, Controller::PadY),
        (SRC_BEAM_L, Controller::Beam),
        (SRC_BEAM_R, Controller::Beam),
    ];
    for (source, c) in cases {
        route_to_level(&mut m, source);
        let change = level_change(&mut m, c);
        eprintln!("source {source} by {c:?} (CC{}): {change:+.1} dB", cc(c));
        assert!(change <= -6.0, "{c:?} did not move source {source}: {change:+.1} dB");
    }
    // A controller does not move another controller's source.
    route_to_level(&mut m, SRC_KNOB1);
    let change = level_change(&mut m, Controller::C2);
    eprintln!("source KNOB1 by C2: {change:+.1} dB");
    assert!(change > -6.0, "C2 moved KNOB1: {change:+.1} dB");
}

#[test]
fn firmware_without_the_setup_c1_moves_nothing() {
    let Some(snap) = snapshot() else { return };
    let mut m = machine(&snap);
    send(&mut m, &[0x90 | CHANNEL, 60, 100]);
    let _ = run(&mut m, 0.5);
    route_to_level(&mut m, SRC_KNOB1);
    let change = level_change(&mut m, Controller::C1);
    eprintln!("C1 before the System slots are assigned: {change:+.1} dB");
    assert!(change > -6.0, "CC{} moved KNOB1 before the setup: {change:+.1} dB", cc(Controller::C1));
}
