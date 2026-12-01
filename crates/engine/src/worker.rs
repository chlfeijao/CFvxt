//! The worker thread: obtains a machine at the play screen (snapshot or boot), then keeps the
//! ring filled with DSP frames and applies queued MIDI at the right cycle.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use machine::Machine;
use machine::dsp::{CPU_HZ, SAMPLE_RATE};

use crate::cache;
use crate::engine::{Config, Options, PanelInput, Status};
use crate::framebuffer::Framebuffer;
use crate::port::TimedMidi;
use crate::setup;
use crate::shared::Shared;
use crate::state::{self, RestoreReport, StateQueue, StateRequest};

/// Full scale of a DSP output word: the chip's 24-bit sample sits in the top 24 bits of the
/// 32-bit word (`GRAM << 8`), so full scale is 2^31. (2^28 is the scale of the pre-DSP voice
/// slots, not of the DSP output; using it here made the output 18 dB too hot and clipped.)
const FULL_SCALE: f32 = 2_147_483_648.0;
/// Cycles per boot step; the stop flag is checked between steps.
const BOOT_STEP_CYCLES: u64 = 100_000_000;
/// Sleep when the ring is full.
const IDLE_SLEEP: Duration = Duration::from_micros(500);
/// Framebuffer publishing interval.
const FB_INTERVAL: Duration = Duration::from_millis(33);
/// How often the native DSP's counters are published.
const DSP_INTERVAL: Duration = Duration::from_millis(250);

/// A MIDI message with the machine cycle at which it takes effect.
struct Scheduled {
    cycle: u64,
    msg: TimedMidi,
}

/// What the audio side and the editor send to the worker.
pub(crate) struct Inputs<'a> {
    pub midi: &'a mut rtrb::Consumer<TimedMidi>,
    pub panel: &'a mpsc::Receiver<PanelInput>,
    pub state: &'a mpsc::Receiver<StateRequest>,
}

/// Worker entry point. Errors become `Status::Failed`.
pub(crate) fn run(
    config: &Config,
    shared: &Shared,
    stop: &AtomicBool,
    frames: &mut rtrb::Producer<[f32; 2]>,
    inputs: &mut Inputs<'_>,
    ring_capacity: usize,
) {
    let started = Instant::now();
    let outcome = (|| -> Result<()> {
        let hash = cache::hash_file(&config.package)
            .with_context(|| format!("hashing {}", config.package.display()))?;
        fs::create_dir_all(&config.cache_dir)
            .with_context(|| format!("creating {}", config.cache_dir.display()))?;
        let snap = cache::snapshot_path(&config.cache_dir, &hash);
        // A saved state is rebuilt on the cached boot snapshot (booted first if the cache has none).
        // When it cannot be used, the engine starts as it would without one, and says why.
        let restored = match config.restore.as_deref() {
            None => None,
            Some(delta) => {
                if !snap.is_file() && boot(config, shared, stop, &snap)?.is_none() {
                    return Ok(());
                }
                Some(state::restore(delta, &hash, &snap))
            }
        };
        let (mut m, from_cache, report) = match restored {
            Some(Ok(m)) => (m, true, RestoreReport::Restored),
            other => {
                let report = match other {
                    Some(Err(reason)) => RestoreReport::Fresh(reason),
                    _ => RestoreReport::NotRequested,
                };
                let cached = if snap.is_file() {
                    shared.set_status(Status::LoadingSnapshot);
                    Machine::load_state(&snap).ok()
                } else {
                    None
                };
                match cached {
                    Some(m) => (m, true, report),
                    None => match boot(config, shared, stop, &snap)? {
                        Some(m) => (m, false, report),
                        None => return Ok(()),
                    },
                }
            }
        };
        if report == RestoreReport::Restored {
            state::resume(&mut m, &config.options).map_err(anyhow::Error::msg)?;
            state::release_held_notes(&mut m);
        } else {
            prepare(&mut m, &config.options)?;
        }
        crate::warm::warm_up(&mut m, &config.options, &config.cache_dir, &hash, stop);
        let origin = m.cycles;
        shared.set_restore(report);
        shared.set_status(Status::Ready { from_cache, elapsed: started.elapsed() });
        let ring = Ring {
            capacity: ring_capacity,
            target: config.options.target_fill_frames,
            preroll: config.options.preroll_frames,
            max_target: config.options.max_fill_frames.max(config.options.target_fill_frames),
        };
        let state_queue = StateQueue { rx: inputs.state, package: hash.clone(), snap: snap.clone() };
        let queues = Queues { frames, midi: &mut *inputs.midi, panel: inputs.panel, state: state_queue };
        play(&mut m, origin, config, shared, stop, queues, ring);
        Ok(())
    })();
    if let Err(e) = outcome {
        shared.set_status(Status::Failed(format!("{e:#}")));
    }
}

/// Boot the package to the play screen and save the snapshot atomically (temp file, then rename).
/// Returns `None` if stopped first.
fn boot(config: &Config, shared: &Shared, stop: &AtomicBool, snap: &Path) -> Result<Option<Machine>> {
    let opts = &config.options;
    let pkg = vsynth_pkg::load(&config.package)
        .with_context(|| format!("loading {}", config.package.display()))?;
    let xt = matches!(pkg.model, vsynth_pkg::Model::VSynthXt);
    let nand = setup::nand_image(&pkg)?;
    let mut m = Machine::new(pkg.flash, setup::machine_model(pkg.model), xt.then_some(nand.raw));
    m.board.log_new_io = false;
    prepare(&mut m, opts)?;
    #[allow(clippy::cast_precision_loss, reason = "boot cycle counts stay far below 2^52")]
    let total = opts.boot_cycles.max(1) as f64;
    while m.cycles < opts.boot_cycles {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let target = (m.cycles + BOOT_STEP_CYCLES).min(opts.boot_cycles);
        m.run_cycles(target);
        m.board.dsp.take_capture();
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "a percentage")]
        #[allow(clippy::cast_precision_loss, reason = "a percentage")]
        let percent = (m.cycles as f64 / total * 100.0).min(100.0) as f32;
        shared.set_status(Status::Booting { percent });
    }
    let tmp = snap.with_extension("snap.tmp");
    m.save_state(&tmp).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, snap).with_context(|| format!("renaming snapshot to {}", snap.display()))?;
    Ok(Some(m))
}

/// Configure a machine at the play screen the way the engine runs it: idle skipping, JIT, native
/// DSP and the audio interrupt. Used for a booted machine and for a loaded snapshot alike, so both
/// start from the same state.
fn prepare(m: &mut Machine, opts: &Options) -> Result<()> {
    m.idle_skip = opts.idle_skip;
    m.idle_profile = false;
    if opts.jit && m.jit_stats().is_none() {
        m.enable_jit().map_err(|e| anyhow::anyhow!("enabling the JIT: {e}"))?;
    }
    if opts.jit {
        m.set_jit_async(opts.jit_async).map_err(|e| anyhow::anyhow!("the JIT compile thread: {e}"))?;
    }
    m.board.dsp_enabled = true;
    m.board.dsp.set_engine(opts.dsp_engine);
    m.board.irl_sources.clear();
    setup::enable_audio(m, opts.audio_period);
    m.board.audio_capture.clear();
    Ok(())
}

/// The two queues the worker talks through.
struct Queues<'a> {
    frames: &'a mut rtrb::Producer<[f32; 2]>,
    midi: &'a mut rtrb::Consumer<TimedMidi>,
    panel: &'a mpsc::Receiver<PanelInput>,
    state: StateQueue<'a>,
}

/// Ring geometry as the worker sees it.
#[derive(Clone, Copy)]
struct Ring {
    /// Exact capacity of the rtrb ring.
    capacity: usize,
    /// Fill the worker keeps queued once the audio side has started.
    target: usize,
    /// Fill that opens the audio side.
    preroll: usize,
    /// Largest fill the margin may grow to after underruns.
    max_target: usize,
}

/// Fill added after an underrun, and the least time between two such increases.
const FILL_STEP: usize = 4096;
const FILL_GROW_INTERVAL: Duration = Duration::from_millis(250);
/// The margin shrinks back by one step after this long without an underrun.
const FILL_DECAY_AFTER: Duration = Duration::from_secs(15);

/// Keep the ring filled until stopped. Produces whole chunks until the ring reaches the target
/// fill, then sleeps briefly; the audio side drains it at the sample rate.
fn play(
    m: &mut Machine,
    origin: u64,
    config: &Config,
    shared: &Shared,
    stop: &AtomicBool,
    queues: Queues<'_>,
    ring: Ring,
) {
    let Queues { frames, midi, panel, state } = queues;
    let opts = &config.options;
    let mut pending: VecDeque<Scheduled> = VecDeque::new();
    let mut last_fb: Option<Instant> = None;
    let mut last_dsp: Option<Instant> = None;
    let mut prerolled = false;
    // The fill the worker keeps. It grows after each underrun (the host is then short of frames
    // and a longer margin absorbs the next slow chunk) and shrinks back when the audio is quiet.
    let mut target = ring.target;
    let mut seen_underruns = shared.underrun_frames.load(Ordering::Relaxed);
    let mut last_grow = Instant::now();
    let mut quiet_since = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        while let Ok(msg) = midi.pop() {
            schedule(&mut pending, origin, msg);
        }
        while let Ok(input) = panel.try_recv() {
            apply_panel(m, input);
        }
        state::serve(m, &state);
        let underruns = shared.underrun_frames.load(Ordering::Relaxed);
        if prerolled && underruns > seen_underruns && last_grow.elapsed() >= FILL_GROW_INTERVAL {
            seen_underruns = underruns;
            last_grow = Instant::now();
            quiet_since = last_grow;
            target = (target + FILL_STEP).min(ring.max_target);
        } else if underruns > seen_underruns {
            seen_underruns = underruns;
            quiet_since = Instant::now();
        } else if target > ring.target && quiet_since.elapsed() >= FILL_DECAY_AFTER {
            quiet_since = Instant::now();
            target = target.saturating_sub(FILL_STEP).max(ring.target);
        }
        let goal = if prerolled { target } else { ring.preroll.max(target) };
        if ring.capacity - frames.slots() >= goal {
            if !prerolled {
                // The audio side starts only once the ring holds the target fill, so the first host
                // buffers are not silence while the JIT is still compiling.
                prerolled = true;
                shared.ready.store(true, Ordering::Release);
            }
            publish_framebuffer(m, shared, &config.framebuffer, &mut last_fb);
            std::thread::sleep(IDLE_SLEEP);
            continue;
        }
        while ring.capacity - frames.slots() < goal && !stop.load(Ordering::Relaxed) {
            let end = m.cycles + opts.chunk_cycles;
            let busy = Instant::now();
            run_chunk(m, end, &mut pending, !prerolled);
            Shared::add(&shared.busy_nanos, busy.elapsed().as_nanos() as u64);
            state::serve(m, &state);
            let mut produced = 0u64;
            for [l, r] in m.board.dsp.take_capture() {
                if frames.push([to_f32(l), to_f32(r)]).is_ok() {
                    produced += 1;
                } else {
                    Shared::add(&shared.dropped_frames, 1);
                }
            }
            Shared::add(&shared.produced_frames, produced);
            shared.cycles.store(m.cycles, Ordering::Relaxed);
            if let Some(j) = m.jit_stats() {
                shared.jit_block_steps.store(j.block_steps, Ordering::Relaxed);
                shared.jit_fallback_steps.store(j.fallback_steps, Ordering::Relaxed);
                shared.jit_compiled.store(j.compiled, Ordering::Relaxed);
            }
            shared.skipped_cycles.store(m.skipped_cycles, Ordering::Relaxed);
            publish_dsp(m, shared, &mut last_dsp);
            // Also publish while catching up: a consumer that keeps the ring from filling must
            // still see the display (publishing is rate-limited to FB_INTERVAL).
            publish_framebuffer(m, shared, &config.framebuffer, &mut last_fb);
        }
        publish_framebuffer(m, shared, &config.framebuffer, &mut last_fb);
    }
}

/// Apply one front-panel input. The panel's reports go to the host over SCIF channel 2.
fn apply_panel(m: &mut Machine, input: PanelInput) {
    match input {
        PanelInput::Analog { ch, value } => {
            let report = m.board.panel.set_analog(ch, value);
            if !report.is_empty() {
                m.board.soc.serial_rx_push(2, &report);
            }
        }
        PanelInput::Touch { x, y, down } => m.set_touch(f64::from(x), f64::from(y), down),
        PanelInput::Switch { switch, down } => m.set_switch(switch, down),
        PanelInput::Tap { switch } => m.tap_switch(switch),
        PanelInput::Dial { steps } => m.turn_dial(steps),
        PanelInput::Knob { knob, value } => m.set_knob(knob, value),
    }
}

/// Queue a message at its cycle, keeping the queue ordered.
fn schedule(pending: &mut VecDeque<Scheduled>, origin: u64, msg: TimedMidi) {
    let cycle = origin + msg.frame.saturating_mul(CPU_HZ) / SAMPLE_RATE;
    let at = pending.partition_point(|s| s.cycle <= cycle);
    pending.insert(at, Scheduled { cycle, msg });
}

/// Run to `end`, stopping at every queued MIDI cycle so the message lands on time. While `hold` is set
/// (before the audio side starts) queued MIDI waits, so a note sent during pre-roll is not applied
/// at the snapshot instant, where the firmware did not act on it.
fn run_chunk(m: &mut Machine, end: u64, pending: &mut VecDeque<Scheduled>, hold: bool) {
    while m.cycles < end {
        if !hold {
            apply_due(m, pending);
        }
        let stop_at = if hold { end } else { pending.front().map_or(end, |s| s.cycle.min(end)) };
        m.run_cycles(stop_at);
    }
    if !hold {
        apply_due(m, pending);
    }
}

/// Deliver every message whose cycle has been reached. A message that is already late goes in now.
fn apply_due(m: &mut Machine, pending: &mut VecDeque<Scheduled>) {
    while pending.front().is_some_and(|s| s.cycle <= m.cycles) {
        if let Some(s) = pending.pop_front() {
            m.board.soc.serial_rx_push(1, &s.msg.bytes[..usize::from(s.msg.len)]);
        }
    }
}

#[allow(clippy::cast_precision_loss, reason = "a 32-bit sample is converted to f32 with bounded error")]
fn to_f32(word: i32) -> f32 {
    (word as f32 / FULL_SCALE).clamp(-1.0, 1.0)
}

/// Publish the native DSP's counters and gate decision, at most every [`DSP_INTERVAL`] (the gate
/// report is a string copy).
fn publish_dsp(m: &Machine, shared: &Shared, last: &mut Option<Instant>) {
    let now = Instant::now();
    if last.is_some_and(|t| now.duration_since(t) < DSP_INTERVAL) {
        return;
    }
    *last = Some(now);
    let cost = m.board.dsp.cost();
    if let Some(n) = cost.native {
        shared.dsp_interpreted.store(n.interpreted, Ordering::Relaxed);
        shared.dsp_native.store(n.native, Ordering::Relaxed);
        shared.dsp_compiles.store(n.compiles, Ordering::Relaxed);
        shared.dsp_failed.store(n.failed, Ordering::Relaxed);
    }
    if let Some(gate) = cost.gate
        && let Ok(mut g) = shared.dsp_gate.lock()
        && *g != gate
    {
        *g = gate;
    }
}

fn publish_framebuffer(m: &Machine, shared: &Shared, fb: &Framebuffer, last: &mut Option<Instant>) {
    if !shared.framebuffer_enabled.load(Ordering::Relaxed) {
        return;
    }
    let now = Instant::now();
    if last.is_some_and(|t| now.duration_since(t) < FB_INTERVAL) {
        return;
    }
    *last = Some(now);
    if let Ok(mut buf) = shared.framebuffer.lock() {
        buf.resize(fb.pixels(), 0);
        m.board.video.render(&mut buf, fb.width, fb.height, fb.base, fb.stride);
    }
}

