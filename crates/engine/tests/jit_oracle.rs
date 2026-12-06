//! Exactness oracle for the JIT and idle skipping on the real OS while notes play: the same chord,
//! from the same boot snapshot, run once the way the engine runs the machine (JIT and idle
//! skipping on) and once on the plain interpreter, must give the same audio, CPU state, SDRAM and
//! counters.
//!
//! Needs the user's V-Synth XT OS package, which is not in the repository. Set `VSYNTH_XT_ZIP` to
//! its path to run; without it the test prints a skip note and passes. `VSYNTH_XT_CACHE` may name the
//! boot-snapshot cache to use (default: a folder under the system temp directory).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use machine::Machine;
use machine::dsp::{CPU_HZ, DspEngine};
use vxt_engine::{Config, Engine, Status};

fn zip() -> Option<PathBuf> {
    let zip = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from);
    if zip.is_none() {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
    }
    zip
}

fn cache_dir() -> PathBuf {
    std::env::var_os("VSYNTH_XT_CACHE").map_or_else(|| std::env::temp_dir().join("vxt-jit-oracle-cache"), PathBuf::from)
}

/// The boot snapshot for the package, booting through the engine first if the cache lacks it.
fn snapshot(zip: &Path) -> PathBuf {
    let cache = cache_dir();
    let hash = vxt_engine::cache::hash_file(zip).expect("hash package");
    let snap = vxt_engine::cache::snapshot_path(&cache, &hash);
    if !snap.is_file() {
        let engine = Engine::start(Config::new(zip, &cache)).expect("spawn engine");
        let status = engine.wait_ready(Duration::from_hours(1));
        assert!(matches!(status, Status::Ready { .. }), "boot failed: {status:?}");
    }
    assert!(snap.is_file(), "no boot snapshot at {}", snap.display());
    snap
}

/// A machine at the play screen with audio running; `jit` turns on the JIT and idle skipping, as
/// the engine runs it, otherwise every step is interpreted.
fn machine(snap: &Path, jit: bool) -> Machine {
    let mut m = Machine::load_state(snap).expect("load snapshot");
    m.idle_profile = false;
    m.idle_skip = jit;
    if jit {
        m.enable_jit().expect("JIT");
        m.set_jit_async(false).expect("JIT sync");
    }
    m.board.dsp_enabled = true;
    m.board.dsp.set_engine(DspEngine::Native);
    m.board.irl_sources.clear();
    vxt_engine::setup::enable_audio(&mut m, vxt_engine::setup::AUDIO_PERIOD_CYCLES);
    m.board.audio_capture.clear();
    m
}

/// Run until `end` cycles in slices of 1/50 s, collecting the DSP's stereo output.
fn run_to(m: &mut Machine, end: u64, out: &mut Vec<[i32; 2]>) {
    while m.cycles < end {
        m.run_cycles((m.cycles + CPU_HZ / 50).min(end));
        out.extend(m.board.dsp.take_capture());
    }
}

/// A four-note chord held for 1.5 s, then released for 1 s.
fn play(m: &mut Machine) -> Vec<[i32; 2]> {
    let start = m.cycles;
    let mut out = Vec::new();
    m.board.soc.serial_rx_push(1, &[0x90, 48, 100, 52, 100, 55, 100, 59, 100]);
    run_to(m, start + CPU_HZ * 3 / 2, &mut out);
    m.board.soc.serial_rx_push(1, &[0x80, 48, 0, 52, 0, 55, 0, 59, 0]);
    run_to(m, start + CPU_HZ * 5 / 2, &mut out);
    out
}

#[test]
fn jit_and_idle_skip_match_the_interpreter_while_playing() {
    let Some(zip) = zip() else { return };
    let snap = snapshot(&zip);

    let t = Instant::now();
    let mut fast = machine(&snap, true);
    let fast_out = play(&mut fast);
    let fast_time = t.elapsed();

    let t = Instant::now();
    let mut slow = machine(&snap, false);
    let slow_out = play(&mut slow);
    let slow_time = t.elapsed();

    eprintln!("jit + idle skip {fast_time:.2?}, interpreter {slow_time:.2?}, {} frames", fast_out.len());
    if let Some(j) = fast.jit_stats() {
        eprintln!("jit: block steps {}, fallback steps {}, compiled {}", j.block_steps, j.fallback_steps, j.compiled);
    }
    assert!(fast_out.iter().any(|f| f[0] != 0 || f[1] != 0), "the chord made no sound");
    assert_eq!(fast.cycles, slow.cycles, "cycle counts differ");
    assert_eq!(fast.steps, slow.steps, "step counts differ");
    assert_eq!(fast.cpu.retired, slow.cpu.retired, "retired instruction counts differ");
    assert_eq!(fast_out.len(), slow_out.len(), "frame counts differ");
    let first_diff = fast_out.iter().zip(&slow_out).position(|(a, b)| a != b);
    assert_eq!(first_diff, None, "audio differs from frame {first_diff:?}");
    assert_eq!(format!("{:?}", fast.cpu), format!("{:?}", slow.cpu), "CPU state differs");
    assert!(fast.board.sdram == slow.board.sdram, "SDRAM differs");
}
