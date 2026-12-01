//! Saved-state tests: a state delta resumes exactly, and the engine saves and restores through it.
//!
//! Needs the user's V-Synth XT OS package, which is not in the repository. Set `VSYNTH_XT_ZIP` to
//! its path to run; without it the test prints a skip note and passes. `VSYNTH_XT_CACHE` may name
//! the boot-snapshot cache to use (default: a folder under the system temp directory, kept between
//! runs so only the first run boots, which takes about a minute).
//!
//! One test function runs the stages in order, because they share the cache and the snapshot file.

#![allow(clippy::cast_precision_loss, reason = "sizes and timings are only printed")]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use machine::Machine;
use machine::delta;
use machine::dsp::DspEngine;
use machine::panel::Switch;
use vxt_engine::{AudioPort, Config, Engine, Framebuffer, RestoreReport, Status};

/// CPU cycles per second of emulated time.
const CPU_HZ: u64 = machine::dsp::CPU_HZ;

/// One scripted input, applied the moment the machine reaches its cycle.
#[derive(Clone, Copy)]
enum Event {
    /// A MIDI message on the port the engine feeds (serial port 1).
    Midi([u8; 3], usize),
    /// Set analog channel `ch` to `value`, reported to the host on SCIF channel 2 as the panel does.
    Analog(u8, u16),
    /// Press and release a front-panel switch.
    Tap(Switch),
}

/// The engine's machine preparation, for a machine built in this test: idle skipping, the JIT
/// compiling on this thread (so results do not depend on timing), the native DSP and the audio
/// interrupt.
fn prepare(m: &mut Machine) {
    m.idle_skip = true;
    m.idle_profile = false;
    m.enable_jit().expect("JIT");
    m.set_jit_async(false).expect("JIT sync");
    m.board.dsp_enabled = true;
    m.board.dsp.set_engine(DspEngine::Native);
    m.board.irl_sources.clear();
    vxt_engine::setup::enable_audio(m, vxt_engine::setup::AUDIO_PERIOD_CYCLES);
    m.board.audio_capture.clear();
}

/// The engine's preparation of a machine rebuilt from a saved state (see `state::resume`): no audio
/// setup, which the saved state already holds.
fn resume(m: &mut Machine) {
    m.idle_skip = true;
    m.idle_profile = false;
    m.enable_jit().expect("JIT");
    m.set_jit_async(false).expect("JIT sync");
    m.board.dsp_enabled = true;
    m.board.dsp.set_engine(DspEngine::Native);
    m.board.dsp.set_capture_limit(usize::MAX);
}

fn apply(m: &mut Machine, event: Event) {
    match event {
        Event::Midi(bytes, len) => m.board.soc.serial_rx_push(1, &bytes[..len]),
        Event::Analog(ch, value) => {
            let report = m.board.panel.set_analog(ch, value);
            if !report.is_empty() {
                m.board.soc.serial_rx_push(2, &report);
            }
        }
        Event::Tap(switch) => m.tap_switch(switch),
    }
}

/// Run `m` to cycle `until`, applying each scheduled event at its cycle and collecting the DSP's
/// stereo output. The same loop shape as the engine's worker.
fn play(m: &mut Machine, until: u64, events: &mut VecDeque<(u64, Event)>, out: &mut Vec<[i32; 2]>) {
    while m.cycles < until {
        let next = events.front().map_or(until, |(at, _)| (*at).min(until));
        let before = m.cycles;
        if next > m.cycles {
            m.run_cycles(next);
        }
        let mut applied = false;
        while events.front().is_some_and(|(at, _)| *at <= m.cycles) {
            let (_, event) = events.pop_front().expect("an event is due");
            apply(m, event);
            applied = true;
        }
        assert!(m.cycles > before || applied, "the machine stopped advancing");
        out.extend(m.board.dsp.take_capture());
    }
}

/// The LCD as the engine renders it for the editor.
fn lcd(m: &Machine) -> Vec<u32> {
    let fb = Framebuffer::default();
    let mut buf = vec![0u32; fb.pixels()];
    m.board.video.render(&mut buf, fb.width, fb.height, fb.base, fb.stride);
    buf
}

/// Schedule `events` at offsets from `origin` (in cycles).
fn schedule(origin: u64, list: &[(u64, Event)]) -> VecDeque<(u64, Event)> {
    list.iter().map(|(offset, event)| (origin + offset, *event)).collect()
}

/// Boot the package through the engine into `cache` if the snapshot is not there yet.
fn ensure_snapshot(zip: &Path, cache: &Path) -> PathBuf {
    let hash = vxt_engine::cache::hash_file(zip).expect("hash package");
    let snap = vxt_engine::cache::snapshot_path(cache, &hash);
    if !snap.is_file() {
        let started = Instant::now();
        let engine = Engine::start(Config::new(zip, cache)).expect("spawn engine");
        let status = engine.wait_ready(Duration::from_hours(1));
        assert!(matches!(status, Status::Ready { .. }), "boot failed: {status:?}");
        eprintln!("boot to the play screen: {:.1} s", started.elapsed().as_secs_f64());
        drop(engine);
    }
    assert!(snap.is_file(), "no boot snapshot at {}", snap.display());
    snap
}

/// Pull audio at the real-time rate for `wall`, as a host does.
fn play_paced(audio: &mut AudioPort, wall: Duration) {
    let start = Instant::now();
    let mut block = [[0.0f32; 2]; 512];
    let mut pulled = 0u64;
    while start.elapsed() < wall {
        let _ = audio.pop_frames(&mut block);
        pulled += block.len() as u64;
        let due = Duration::from_secs_f64(pulled as f64 / 44_100.0);
        if let Some(wait) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
    }
}

#[test]
#[allow(clippy::too_many_lines, reason = "the stages run in order and share their state")]
fn saved_state_resumes_exactly_and_the_engine_restores_it() {
    let Some(zip) = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from) else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let cache = std::env::var_os("VSYNTH_XT_CACHE")
        .map_or_else(|| std::env::temp_dir().join("vxt-state-test-cache"), PathBuf::from);
    let snap = ensure_snapshot(&zip, &cache);
    let package = vxt_engine::cache::hash_file(&zip).expect("hash package");

    // Stage 1: the same machine, run twice from the same base, must agree exactly after a save.
    let base = delta::snapshot_payload(&snap).expect("base payload");
    let mut original = Machine::load_state(&snap).expect("load boot snapshot");
    prepare(&mut original);
    let origin = original.cycles;
    let mut audio_original = Vec::new();

    let at_boot = original.state_delta(&base, &package);
    eprintln!("delta at the boot snapshot itself: {} bytes", at_boot.len());

    // Phase 1: a program change, then a few panel edits and a switch, then one second of play.
    let mut phase1 = schedule(
        origin,
        &[
            (0, Event::Midi([0xC0, 5, 0], 2)),
            (CPU_HZ / 5, Event::Analog(3, 700)),
            (CPU_HZ / 4, Event::Analog(7, 120)),
            (CPU_HZ / 3, Event::Tap(Switch::Num3)),
        ],
    );
    play(&mut original, origin + CPU_HZ, &mut phase1, &mut audio_original);

    let t_save = Instant::now();
    let payload = original.payload();
    let payload_time = t_save.elapsed();
    let t_delta = Instant::now();
    let saved = original.state_delta(&base, &package);
    let delta_time = t_delta.elapsed();
    eprintln!(
        "state: payload {:.1} MiB in {:.0} ms; delta {} bytes ({:.1} KiB) in {:.0} ms",
        payload.len() as f64 / 1_048_576.0,
        payload_time.as_secs_f64() * 1000.0,
        saved.len(),
        saved.len() as f64 / 1024.0,
        delta_time.as_secs_f64() * 1000.0,
    );
    let t_restore = Instant::now();
    let mut restored = Machine::from_delta(&base, &saved, &package).expect("apply delta");
    resume(&mut restored);
    eprintln!("restore (decode + prepare): {:.0} ms", t_restore.elapsed().as_secs_f64() * 1000.0);
    assert!(restored.payload() == payload, "the rebuilt state encodes differently from the saved one");

    // Phase 2: the same future input to both, compared sample for sample and on the LCD.
    let future = |at: u64| {
        vec![
            (at, Event::Midi([0x90, 60, 100], 3)),
            (at + CPU_HZ / 3, Event::Tap(Switch::Num5)),
            (at + CPU_HZ / 2, Event::Midi([0x80, 60, 0], 3)),
        ]
    };
    let now = original.cycles;
    let mut events_a = schedule(now, &future(0));
    let mut events_b = schedule(now, &future(0));
    let mut audio_a = Vec::new();
    let mut audio_b = Vec::new();
    play(&mut original, now + CPU_HZ, &mut events_a, &mut audio_a);
    play(&mut restored, now + CPU_HZ, &mut events_b, &mut audio_b);
    assert!(audio_a.len() > 40_000, "a second of audio, got {} frames", audio_a.len());
    assert!(audio_a == audio_b, "the next second of audio differs after the restore");
    assert!(lcd(&original) == lcd(&restored), "the LCD differs after the restore");
    assert!(original.payload() == restored.payload(), "the states differ after the second second");
    let nonzero = audio_a.iter().filter(|f| f[0] != 0 || f[1] != 0).count();
    eprintln!("resumed identically: {} frames compared, {} non-silent", audio_a.len(), nonzero);

    // Stage 2: the engine saves a delta while it plays, and a fresh engine restores it.
    let mut engine = Engine::start(Config::new(&zip, &cache)).expect("spawn engine");
    assert!(matches!(engine.wait_ready(Duration::from_hours(1)), Status::Ready { from_cache: true, .. }));
    let mut audio_port = engine.take_audio().expect("audio port");
    assert!(
        matches!(engine.restore_report(), RestoreReport::NotRequested),
        "no delta was given, so none was used"
    );
    audio_port.send_midi(audio_port.consumed(), &[0xC0, 5]);
    play_paced(&mut audio_port, Duration::from_millis(1500));
    let before_stats = engine.stats();
    eprintln!("fresh engine before the save: {} underrun frames in {} produced", before_stats.underrun_frames, before_stats.produced_frames);
    let t_request = Instant::now();
    let engine_delta = engine.request_state(Duration::from_secs(5)).expect("request state");
    eprintln!(
        "engine request_state: {} bytes ({:.1} KiB) in {:.0} ms, worker paused for the encoding",
        engine_delta.len(),
        engine_delta.len() as f64 / 1024.0,
        t_request.elapsed().as_secs_f64() * 1000.0
    );
    drop(audio_port);
    drop(engine);

    let mut tampered = engine_delta.clone();
    tampered[machine::delta::TAG_OFFSET] ^= 0x01; // first character of the package tag
    let mut config = Config::new(&zip, &cache);
    config.restore = Some(tampered);
    let other = Engine::start(config).expect("spawn engine");
    assert!(matches!(other.wait_ready(Duration::from_hours(1)), Status::Ready { .. }));
    match other.restore_report() {
        RestoreReport::Fresh(reason) => eprintln!("a saved state for another package is refused: {reason}"),
        report => panic!("a saved state for another package was used: {report:?}"),
    }
    drop(other);

    let mut config = Config::new(&zip, &cache);
    config.restore = Some(engine_delta);
    let t_start = Instant::now();
    let mut restored_engine = Engine::start(config).expect("spawn engine");
    let status = restored_engine.wait_ready(Duration::from_hours(1));
    assert!(matches!(status, Status::Ready { from_cache: true, .. }), "restored engine: {status:?}");
    eprintln!("restored engine ready in {:.2} s", t_start.elapsed().as_secs_f64());
    assert_eq!(restored_engine.restore_report(), RestoreReport::Restored);
    let mut port = restored_engine.take_audio().expect("audio port");
    play_paced(&mut port, Duration::from_secs(1));
    let final_stats = restored_engine.stats();
    eprintln!(
        "restored engine: {} frames produced, {} underrun frames",
        final_stats.produced_frames, final_stats.underrun_frames
    );
    assert!(final_stats.produced_frames > 0, "the restored engine produces audio");
}
