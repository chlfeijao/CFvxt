//! State shared between the worker thread, the audio side and the handle.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::Status;
use crate::state::RestoreReport;

/// Counters and published state. Everything here is lock-free except the status and framebuffer,
/// which the audio side never touches.
pub(crate) struct Shared {
    pub status: Mutex<Status>,
    /// Audio calls that found fewer frames than requested.
    pub underrun_calls: AtomicU64,
    /// Frames the audio side had to fill with silence.
    pub underrun_frames: AtomicU64,
    /// Stereo frames the worker pushed into the ring.
    pub produced_frames: AtomicU64,
    /// MIDI sends refused because the queue was full. The caller keeps the message and retries
    /// (see `AudioPort::send_midi`), so this counts attempts, not lost messages.
    pub dropped_midi: AtomicU64,
    /// Worker frames that did not fit the ring (should stay zero).
    pub dropped_frames: AtomicU64,
    /// When set, the worker publishes the framebuffer about 30 times per second.
    pub framebuffer_enabled: AtomicBool,
    /// Set once the worker is producing audio.
    pub ready: AtomicBool,
    /// Machine cycles and idle-skipped cycles, as of the last chunk.
    pub cycles: AtomicU64,
    pub skipped_cycles: AtomicU64,
    /// Nanoseconds the worker has spent running the machine.
    pub busy_nanos: AtomicU64,
    /// JIT counters as of the last chunk: steps run in compiled blocks, steps interpreted, blocks compiled.
    pub jit_block_steps: AtomicU64,
    pub jit_fallback_steps: AtomicU64,
    pub jit_compiled: AtomicU64,
    /// Native DSP counters, refreshed a few times a second: frames run by the interpreter and by
    /// kernels, kernel compiles and failed compiles. And the kernel gate's last decision.
    pub dsp_interpreted: AtomicU64,
    pub dsp_native: AtomicU64,
    pub dsp_compiles: AtomicU64,
    pub dsp_failed: AtomicU64,
    pub dsp_gate: Mutex<String>,
    /// Latest published framebuffer, `0x00RRGGBB` pixels.
    pub framebuffer: Mutex<Vec<u32>>,
    /// Whether the saved state was used, or why it was not.
    pub restore: Mutex<RestoreReport>,
}

impl Shared {
    pub fn new(pixels: usize) -> Self {
        Self {
            status: Mutex::new(Status::Starting),
            underrun_calls: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
            produced_frames: AtomicU64::new(0),
            dropped_midi: AtomicU64::new(0),
            dropped_frames: AtomicU64::new(0),
            framebuffer_enabled: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            cycles: AtomicU64::new(0),
            skipped_cycles: AtomicU64::new(0),
            busy_nanos: AtomicU64::new(0),
            jit_block_steps: AtomicU64::new(0),
            jit_fallback_steps: AtomicU64::new(0),
            jit_compiled: AtomicU64::new(0),
            dsp_interpreted: AtomicU64::new(0),
            dsp_native: AtomicU64::new(0),
            dsp_compiles: AtomicU64::new(0),
            dsp_failed: AtomicU64::new(0),
            dsp_gate: Mutex::new(String::new()),
            framebuffer: Mutex::new(vec![0; pixels]),
            restore: Mutex::new(RestoreReport::NotRequested),
        }
    }

    pub fn set_restore(&self, report: RestoreReport) {
        if let Ok(mut r) = self.restore.lock() {
            *r = report;
        }
    }

    pub fn restore(&self) -> RestoreReport {
        self.restore.lock().map_or(RestoreReport::NotRequested, |r| r.clone())
    }

    pub fn set_status(&self, status: Status) {
        if let Ok(mut s) = self.status.lock() {
            *s = status;
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().map_or(Status::Failed("status lock poisoned".into()), |s| s.clone())
    }

    pub fn add(counter: &AtomicU64, by: u64) {
        counter.fetch_add(by, Ordering::Relaxed);
    }
}
