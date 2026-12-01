//! The engine handle: starts the worker thread, hands out the audio port and reports status.

use std::io;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use machine::dsp::DspEngine;
pub use machine::panel::Switch;

use crate::framebuffer::Framebuffer;
use crate::port::AudioPort;
use crate::shared::Shared;
use crate::state::{RestoreReport, StateRequest, StateRequester};
use crate::{setup, worker};

/// MIDI messages that can wait for the worker at once. The worker drains the queue only while it
/// runs its chunk loop, so a long boot or a slow chunk lets it fill up. A full queue makes
/// `AudioPort::send_midi` return `false` (the caller keeps the message and retries), so this size
/// is a latency bound, not a loss bound.
const MIDI_CAPACITY: usize = 8192;
/// Frames the worker may produce in one chunk, beyond the target fill.
const HEADROOM_FRAMES: usize = 64;

/// Tuning of the engine. The defaults match the play snapshot the batch runner makes.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools, reason = "independent switches, each read in one place")]
pub struct Options {
    /// CPU cycle at which the package reaches the play screen; the snapshot is taken here.
    pub boot_cycles: u64,
    /// Audio interrupt period in CPU cycles (`--irl 13:P --dma-latency P`).
    pub audio_period: u64,
    /// Stereo frames (44.1 kHz) the worker keeps queued ahead of the audio side. This is the steady
    /// latency: 4096 frames is about 93 ms, enough for the worker's usual 50-120 ms stalls.
    pub target_fill_frames: usize,
    /// Frames the worker must queue before the audio side starts, so a cold JIT or a slow chunk
    /// does not reach the host as silence. The worker holds up to this much after the start.
    pub preroll_frames: usize,
    /// CPU cycles run per worker iteration. Bounds how late a MIDI message can be applied.
    pub chunk_cycles: u64,
    /// Run the block JIT.
    pub jit: bool,
    /// Skip idle loops exactly (results are identical; it only saves host time).
    pub idle_skip: bool,
    /// DSP implementation. The native engine is the one used for the play snapshot.
    pub dsp_engine: DspEngine,
    /// Run the worker in the user-interactive `QoS` class (macOS), so a busy host does not push it
    /// off the performance cores.
    pub worker_qos: bool,
    /// Queue the blocks of a scripted session for compilation when the engine starts (see `warm`).
    /// With `jit_async` they are installed by the workers while audio plays; without it they are
    /// compiled on the calling thread before the engine reports ready.
    pub warm_jit: bool,
    /// Largest fill (stereo frames) the worker may grow to after underruns. Growth is not reported
    /// to the host as latency; the default latency is `target_fill_frames`.
    pub max_fill_frames: usize,
    /// Executions a block needs before the JIT compiles it. Colder code is interpreted, which costs
    /// a few microseconds per block instead of about a millisecond to compile.
    pub jit_hot_after: u32,
    /// Compile on a worker thread, so the emulation thread never generates code. A block is
    /// interpreted until its compile is installed (see `sh4_jit::Jit::set_async`).
    pub jit_async: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            boot_cycles: 15_000_000_000,
            audio_period: setup::AUDIO_PERIOD_CYCLES,
            target_fill_frames: 4096,
            preroll_frames: 44_100,
            chunk_cycles: 200_000,
            jit: true,
            idle_skip: true,
            dsp_engine: DspEngine::Native,
            worker_qos: true,
            warm_jit: true,
            max_fill_frames: 22_050,
            jit_hot_after: 8,
            jit_async: true,
        }
    }
}

/// Everything the engine needs to start.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The user's V-Synth OS package (the ZIP file; directories are not hashed).
    pub package: PathBuf,
    /// Directory for boot snapshots. Created if missing.
    pub cache_dir: PathBuf,
    /// Tuning.
    pub options: Options,
    /// Display framebuffer published by the worker when enabled.
    pub framebuffer: Framebuffer,
    /// A saved state to continue from instead of the boot (a delta made by
    /// [`EngineHandle::request_state`]). Used only if it matches this package and the cached boot
    /// snapshot; otherwise the engine starts fresh and [`EngineHandle::restore_report`] says why.
    pub restore: Option<Vec<u8>>,
}

impl Config {
    /// A configuration with default tuning and framebuffer, starting fresh.
    pub fn new(package: impl Into<PathBuf>, cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            package: package.into(),
            cache_dir: cache_dir.into(),
            options: Options::default(),
            framebuffer: Framebuffer::default(),
            restore: None,
        }
    }
}

/// Progress of the worker.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// The worker has not started the package yet.
    Starting,
    /// Booting from the package; `percent` of `Options::boot_cycles`.
    Booting { percent: f32 },
    /// Reading the cached boot snapshot for this package.
    LoadingSnapshot,
    /// Producing audio. `from_cache` tells whether a snapshot was loaded instead of booting.
    Ready { from_cache: bool, elapsed: Duration },
    /// Startup or a worker error. The engine produces no audio after this.
    Failed(String),
}

/// Counters since the engine started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Audio calls that found too few frames.
    pub underrun_calls: u64,
    /// Frames the audio side filled with silence.
    pub underrun_frames: u64,
    /// Stereo frames the worker has produced.
    pub produced_frames: u64,
    /// MIDI sends refused because the queue was full (attempts; the plugin retries them).
    pub dropped_midi: u64,
    /// Frames the worker could not queue (zero unless the ring is misjudged).
    pub dropped_frames: u64,
    /// Machine cycles run since reset, as of the last worker chunk.
    pub cycles: u64,
    /// Cycles jumped over by idle-loop skipping, as of the last worker chunk.
    pub skipped_cycles: u64,
    /// Nanoseconds the worker spent running the machine (excluding sleeps), since start.
    pub worker_busy_nanos: u64,
    /// Steps the JIT ran inside compiled blocks, and steps the host interpreted instead.
    pub jit_block_steps: u64,
    pub jit_fallback_steps: u64,
    /// Blocks compiled by the JIT so far.
    pub jit_compiled: u64,
    /// Native DSP: frames run by the interpreter and by kernels, kernel compiles, failed compiles
    /// (refreshed a few times a second).
    pub dsp_interpreted: u64,
    pub dsp_native: u64,
    pub dsp_compiles: u64,
    pub dsp_failed: u64,
}

/// An input to the front-panel microcontroller model. The worker applies these between chunks, in
/// the order they were sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelInput {
    /// Set analog channel `ch` (0..32) to a 10-bit `value`. The panel reports the change to the
    /// host over SCIF channel 2, as the real panel does.
    Analog { ch: u8, value: u16 },
    /// Pen on the LCD at pixel `(x, y)` (0..320 by 0..240), down or lifted. The panel converts the
    /// pixel to raw touch values with the firmware's calibration and reports them over SCIF.
    Touch { x: u16, y: u16, down: bool },
    /// Press (`down`) or release a front-panel switch. Repeat keys (INC, DEC, the cursor keys) keep
    /// repeating while held.
    Switch { switch: Switch, down: bool },
    /// Tap a front-panel switch: press, then release after 100 ms.
    Tap { switch: Switch },
    /// Turn the value dial by `steps` detents (`+` up, `-` down). Each detent is one encoder packet.
    Dial { steps: i8 },
    /// Set edit knob `knob` (0..8, the number shown on the LCD minus one) to `value` (0..=127). The
    /// knob acts on the parameter shown at that number on the current page.
    Knob { knob: u8, value: u8 },
}

/// Entry point: `Engine::start(config)` returns a running engine.
pub struct Engine;

impl Engine {
    /// Start the worker thread. Booting or loading happens on that thread; poll [`EngineHandle::status`].
    ///
    /// # Errors
    /// Fails only if the thread cannot be spawned.
    pub fn start(config: Config) -> io::Result<EngineHandle> {
        let pixels = config.framebuffer.pixels();
        let shared = Arc::new(Shared::new(pixels));
        let stop = Arc::new(AtomicBool::new(false));
        let target = config.options.target_fill_frames;
        let bound = (config.options.chunk_cycles * machine::dsp::SAMPLE_RATE / machine::dsp::CPU_HZ) as usize
            + HEADROOM_FRAMES;
        let max_fill = config.options.max_fill_frames.max(target);
        let ring_capacity = max_fill.max(config.options.preroll_frames) + 2 * bound;
        let (mut frame_tx, frame_rx) = rtrb::RingBuffer::new(ring_capacity);
        let (midi_tx, mut midi_rx) = rtrb::RingBuffer::new(MIDI_CAPACITY);
        let (panel_tx, panel_rx) = mpsc::channel();
        let (state_tx, state_rx) = mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        let worker_stop = Arc::clone(&stop);
        let worker_qos = config.options.worker_qos;
        let thread = std::thread::Builder::new().name("vxt-engine".into()).spawn(move || {
            if worker_qos {
                // User-interactive: in VCV Rack a user-initiated worker ran at about 0.6x the speed
                // it gets alone (executed cycles per busy second), so heavy patches fell behind.
                // The host's real-time audio threads still outrank this class.
                let _promoted = crate::qos::set_user_interactive();
            }
            let mut inputs = worker::Inputs { midi: &mut midi_rx, panel: &panel_rx, state: &state_rx };
            worker::run(&config, &worker_shared, &worker_stop, &mut frame_tx, &mut inputs, ring_capacity);
        })?;
        let audio = AudioPort::new(frame_rx, midi_tx, Arc::clone(&shared));
        Ok(EngineHandle {
            shared,
            stop,
            thread: Some(thread),
            audio: Some(audio),
            panel: panel_tx,
            state: state_tx,
            started: Instant::now(),
        })
    }
}

/// A running engine. Dropping it stops and joins the worker.
pub struct EngineHandle {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    audio: Option<AudioPort>,
    panel: mpsc::Sender<PanelInput>,
    state: mpsc::Sender<StateRequest>,
    started: Instant,
}

impl EngineHandle {
    /// Save the engine's state: the delta of its current state against the cached boot snapshot.
    /// The worker pauses for the time it takes to encode the state (it is not making audio then);
    /// the delta is computed on another thread. The whole call is bounded by `timeout`, so it
    /// fails rather than waits when the worker is busy booting or stalled. Call it from a
    /// non-audio thread.
    ///
    /// # Errors
    /// Fails if the engine has no state to give (still booting, or stopped), does not reach a
    /// chunk boundary in time, or the cached boot snapshot is missing or unreadable.
    pub fn request_state(&self, timeout: Duration) -> Result<Vec<u8>, String> {
        self.state_requester().request(timeout)
    }

    /// A handle that can request state without borrowing the engine, for use on other threads.
    #[must_use]
    pub fn state_requester(&self) -> StateRequester {
        StateRequester::new(self.state.clone())
    }

    /// Whether the saved state given in [`Config::restore`] was used, or why it was not.
    #[must_use]
    pub fn restore_report(&self) -> RestoreReport {
        self.shared.restore()
    }

    /// Current worker status.
    #[must_use]
    pub fn status(&self) -> Status {
        self.shared.status()
    }

    /// Time since the engine was started.
    #[must_use]
    pub fn uptime(&self) -> Duration {
        self.started.elapsed()
    }

    /// The audio end of the engine. Available once; move it to the audio thread.
    pub fn take_audio(&mut self) -> Option<AudioPort> {
        self.audio.take()
    }

    /// Counters since start.
    #[must_use]
    pub fn stats(&self) -> Stats {
        Stats {
            underrun_calls: self.shared.underrun_calls.load(Ordering::Relaxed),
            underrun_frames: self.shared.underrun_frames.load(Ordering::Relaxed),
            produced_frames: self.shared.produced_frames.load(Ordering::Relaxed),
            dropped_midi: self.shared.dropped_midi.load(Ordering::Relaxed),
            dropped_frames: self.shared.dropped_frames.load(Ordering::Relaxed),
            cycles: self.shared.cycles.load(Ordering::Relaxed),
            skipped_cycles: self.shared.skipped_cycles.load(Ordering::Relaxed),
            worker_busy_nanos: self.shared.busy_nanos.load(Ordering::Relaxed),
            jit_block_steps: self.shared.jit_block_steps.load(Ordering::Relaxed),
            jit_fallback_steps: self.shared.jit_fallback_steps.load(Ordering::Relaxed),
            jit_compiled: self.shared.jit_compiled.load(Ordering::Relaxed),
            dsp_interpreted: self.shared.dsp_interpreted.load(Ordering::Relaxed),
            dsp_native: self.shared.dsp_native.load(Ordering::Relaxed),
            dsp_compiles: self.shared.dsp_compiles.load(Ordering::Relaxed),
            dsp_failed: self.shared.dsp_failed.load(Ordering::Relaxed),
        }
    }

    /// The native DSP kernel gate's last decision, for diagnostics (empty before the first one).
    #[must_use]
    pub fn dsp_gate(&self) -> String {
        self.shared.dsp_gate.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Queue an input for the front-panel model. Returns `false` if the worker has stopped. Safe to
    /// call from any thread except the audio thread (it takes no locks, but it is not needed there).
    pub fn send_panel_input(&self, input: PanelInput) -> bool {
        self.panel.send(input).is_ok()
    }

    /// Turn framebuffer publishing on or off (about 30 times per second while on).
    pub fn set_framebuffer_enabled(&self, on: bool) {
        self.shared.framebuffer_enabled.store(on, Ordering::Relaxed);
    }

    /// Copy of the latest published framebuffer (`0x00RRGGBB`), or `None` while publishing is off.
    #[must_use]
    pub fn framebuffer(&self) -> Option<Vec<u32>> {
        if !self.shared.framebuffer_enabled.load(Ordering::Relaxed) {
            return None;
        }
        self.shared.framebuffer.lock().ok().map(|f| f.clone())
    }

    /// Block until the worker is ready or failed, or until `timeout`. Returns the last status.
    #[must_use]
    pub fn wait_ready(&self, timeout: Duration) -> Status {
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.status();
            if matches!(status, Status::Ready { .. } | Status::Failed(_)) || Instant::now() >= deadline {
                return status;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _joined = thread.join();
        }
    }
}
