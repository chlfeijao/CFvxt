//! The engine slot shared by the plugin (audio thread and lifecycle) and the editor (GUI thread).
//!
//! Three parties touch the engine, and none of them waits for another:
//!
//! - The **slot** mutex holds the engine handle. Only the plugin's lifecycle and the GUI take it;
//!   the audio thread never does.
//! - The **handoff** mutex carries a freshly started [`AudioPort`] from the lifecycle or GUI thread
//!   to the audio thread, and the port it replaces back again. The audio thread only ever
//!   `try_lock`s it and keeps the port it already has when that fails, so a restart never silences
//!   the block or loses its MIDI. Ports are dropped on the lifecycle thread, never on the audio
//!   thread.
//! - The audio thread owns the live [`AudioPort`] outright (see `lib.rs`).
//!
//! Lifetime: the engine belongs to one plugin instance. It is stopped when the instance is dropped,
//! and when the host deactivates the instance and does not activate it again within
//! [`PARK_GRACE`] (see [`Hub::park`]). A parked engine is not logged. Its newest state is kept, so
//! the next start restores it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use vxt_engine::{AudioPort, Config, Engine, EngineHandle, Options, PanelInput, RestoreReport, Stats, Status, StateRequester};

use crate::config;
use crate::state::SavedState;

/// How long a deactivated plugin keeps its engine before the engine is stopped. A host that
/// activates the instance again within this time gets the running engine back, without a boot.
pub const PARK_GRACE: Duration = Duration::from_secs(5);

/// Engine handle and what the editor needs to describe it.
#[derive(Default)]
struct Slot {
    package: Option<PathBuf>,
    engine: Option<EngineHandle>,
    error: Option<String>,
}

/// Ports moving between the lifecycle and the audio thread. See the module docs.
#[derive(Default)]
struct Handoff {
    /// The port the audio thread should switch to at its next block.
    incoming: Option<AudioPort>,
    /// The port the audio thread switched away from. Dropped by the lifecycle thread.
    retired: Option<AudioPort>,
}

/// Engine state as the editor shows it. Taken under the lock, so the values are consistent.
pub struct Snapshot {
    /// The package the engine runs (or is starting with), if any.
    pub package: Option<PathBuf>,
    /// Worker status. `None` when no engine is running.
    pub status: Option<Status>,
    /// Why the engine could not be started, if it could not.
    pub error: Option<String>,
    /// Counters since the engine started.
    pub stats: Option<Stats>,
}

/// Shared engine state. Created once per plugin instance and cloned into the editor.
pub struct Hub {
    slot: Mutex<Slot>,
    handoff: Mutex<Handoff>,
    /// Whether the editor is open and wants the framebuffer published.
    framebuffer_wanted: AtomicBool,
    /// Bumped whenever the engine is replaced, so the editor can re-send its panel state.
    generation: AtomicU64,
    /// Latency reported to the host, in milliseconds, as `f32` bits.
    latency_ms: AtomicU32,
    /// Set by the editor's PANIC key; the audio thread sends all-notes-off and clears it.
    all_notes_off: AtomicBool,
    /// The saved state: the newest delta, the one waiting for the next start, the refresher's
    /// bookkeeping. See `state`.
    pub(crate) saved: SavedState,
    /// Set while the host has deactivated the plugin and the engine is kept only for the grace
    /// period. Cleared by any engine change or activation.
    parked: AtomicBool,
    /// Bumped by every park and unpark, so a pending release knows whether it was superseded.
    park_generation: AtomicU64,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    #[must_use]
    pub fn new() -> Self {
        Self {
            slot: Mutex::new(Slot::default()),
            handoff: Mutex::new(Handoff::default()),
            framebuffer_wanted: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            latency_ms: AtomicU32::new(0),
            all_notes_off: AtomicBool::new(false),
            saved: {
                // Start the saved state's clock here, not on the audio thread's first MIDI message.
                crate::state::epoch();
                SavedState::default()
            },
            parked: AtomicBool::new(false),
            park_generation: AtomicU64::new(0),
        }
    }

    /// Start the engine for `package` unless it already runs that package.
    pub fn ensure_package(&self, package: &Path) {
        self.unpark();
        let running = {
            let slot = self.lock_slot();
            slot.package.as_deref() == Some(package) && slot.engine.is_some()
        };
        if !running {
            self.set_package(package);
        }
    }

    /// Replace the engine with one that runs `package`. The old engine is stopped on a helper
    /// thread, because joining its worker can take a while. The audio thread switches to the new
    /// port at its next block, without losing MIDI on the way. Does nothing new once the hub is
    /// stopped: an engine that finishes booting after the plugin was dropped is stopped at once.
    pub fn set_package(&self, package: &Path) {
        self.unpark();
        let old = {
            let mut slot = self.lock_slot();
            slot.package = Some(package.to_path_buf());
            slot.error = None;
            slot.engine.take()
        };
        self.generation.fetch_add(1, Ordering::Relaxed);
        // The port the audio thread last retired is no longer needed; drop it here, not there.
        let retired = self.lock_handoff().retired.take();
        drop(retired);
        if let Some(old) = old {
            stop_in_background(old);
        }

        let restore = self.saved.take_pending();
        match Self::start(package, restore) {
            Ok(mut handle) => {
                handle.set_framebuffer_enabled(self.framebuffer_wanted.load(Ordering::Relaxed));
                let audio = handle.take_audio();
                let mut slot = self.lock_slot();
                if self.saved.is_stopping() {
                    drop(slot);
                    stop_in_background(handle);
                    return;
                }
                let displaced = slot.engine.replace(handle);
                if let Some(audio) = audio {
                    self.offer_audio(audio);
                }
                drop(slot);
                if let Some(displaced) = displaced {
                    stop_in_background(displaced);
                }
            }
            Err(e) => {
                self.lock_slot().error = Some(e);
            }
        }
    }

    /// The host deactivated the plugin. The engine keeps running for [`PARK_GRACE`], and is then
    /// stopped unless the plugin is activated again first. Its newest state is kept for the next
    /// start. A plugin the host has parked but never destroys therefore holds no engine for good.
    pub fn park(self: &Arc<Self>) {
        self.park_for(PARK_GRACE);
    }

    fn park_for(self: &Arc<Self>, grace: Duration) {
        if self.saved.is_stopping() {
            return;
        }
        self.parked.store(true, Ordering::Release);
        let generation = self.park_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let weak = Arc::downgrade(self);
        let spawned = std::thread::Builder::new().name("vxt-park".into()).spawn(move || {
            std::thread::sleep(grace);
            if let Some(hub) = weak.upgrade() {
                hub.release_if_parked(generation);
            }
        });
        if let Err(e) = spawned {
            log::warn!("VXT Emulator: the idle engine is not released: {e}");
        }
    }

    /// Stop the engine if the park `generation` is still the current one. Runs on the park thread.
    fn release_if_parked(&self, generation: u64) {
        if self.park_generation.load(Ordering::Acquire) != generation || self.saved.is_stopping() {
            return;
        }
        // Take the newest state while the engine still runs, if it changed since the last delta.
        if self.saved.is_dirty() {
            self.run_refresh(Instant::now());
        }
        let engine = {
            let mut slot = self.lock_slot();
            if self.park_generation.load(Ordering::Acquire) != generation {
                return;
            }
            self.saved.keep_newest_for_restart();
            slot.engine.take()
        };
        drop(engine);
    }

    /// Cancel a pending release: the plugin is active, or its engine is being replaced.
    fn unpark(&self) {
        self.parked.store(false, Ordering::Release);
        self.park_generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Whether the host has deactivated the plugin and the engine is only kept for the grace period.
    pub(crate) fn is_parked(&self) -> bool {
        self.parked.load(Ordering::Acquire)
    }

    fn start(package: &Path, restore: Option<Vec<u8>>) -> Result<EngineHandle, String> {
        let cache = config::cache_dir().ok_or("no application support folder for the snapshot cache")?;
        let config = Config { options: Options::default(), restore, ..Config::new(package, cache) };
        Engine::start(config).map_err(|e| format!("could not start the engine thread: {e}"))
    }

    /// Whether an engine handle is held (started or starting).
    pub(crate) fn has_engine(&self) -> bool {
        self.lock_slot().engine.is_some()
    }

    /// The package the engine was started with, if any.
    pub(crate) fn package(&self) -> Option<PathBuf> {
        self.lock_slot().package.clone()
    }

    /// A requester for the engine, if it is ready. The slot lock is released before any waiting.
    pub(crate) fn ready_requester(&self) -> Option<StateRequester> {
        let slot = self.lock_slot();
        let engine = slot.engine.as_ref()?;
        matches!(engine.status(), Status::Ready { .. }).then(|| engine.state_requester())
    }

    /// Why the engine did or did not use its saved state, once it is ready.
    pub(crate) fn engine_restore_report(&self) -> Option<RestoreReport> {
        let slot = self.lock_slot();
        let engine = slot.engine.as_ref()?;
        matches!(engine.status(), Status::Ready { .. }).then(|| engine.restore_report())
    }

    /// Stop the engine now (used when the plugin is dropped), and free the cached snapshot payload.
    pub fn stop(&self) {
        self.saved.stop();
        let old = self.lock_slot().engine.take();
        let handoff = std::mem::take(&mut *self.lock_handoff());
        drop(handoff);
        drop(old);
        vxt_engine::release_snapshot_base();
    }

    /// Audio thread, once per block: if a new port is waiting, switch `current` to it and hand the
    /// old one back for the lifecycle thread to drop. Returns `true` when the port changed.
    ///
    /// Never blocks: if the handoff lock is busy, the current port stays and this returns `false`.
    /// The caller must not drop anything it gets back here, and must not allocate.
    pub fn exchange_audio(&self, current: &mut Option<AudioPort>) -> bool {
        let Ok(mut handoff) = self.handoff.try_lock() else {
            return false;
        };
        // Do not overwrite a retired port the lifecycle thread has not taken yet.
        if handoff.incoming.is_none() || handoff.retired.is_some() {
            return false;
        }
        let old = std::mem::replace(current, handoff.incoming.take());
        handoff.retired = old;
        true
    }

    /// Queue `audio` for the audio thread. Any port still waiting there is dropped here.
    fn offer_audio(&self, audio: AudioPort) {
        let superseded = self.lock_handoff().incoming.replace(audio);
        drop(superseded);
    }

    /// Ask the audio thread to release every note (the PANIC key).
    pub fn request_all_notes_off(&self) {
        self.all_notes_off.store(true, Ordering::Release);
    }

    /// Take the pending all-notes-off request, if any. Called once per audio block.
    pub fn take_all_notes_off(&self) -> bool {
        self.all_notes_off.swap(false, Ordering::AcqRel)
    }

    /// Queue an input for the front-panel model. `false` when no engine is running.
    pub fn panel_input(&self, input: PanelInput) -> bool {
        self.saved.note_input();
        self.lock_slot().engine.as_ref().is_some_and(|e| e.send_panel_input(input))
    }

    /// Turn framebuffer publishing on or off. Applied now and to every engine started later.
    pub fn set_framebuffer_wanted(&self, on: bool) {
        self.framebuffer_wanted.store(on, Ordering::Relaxed);
        if let Some(engine) = self.lock_slot().engine.as_ref() {
            engine.set_framebuffer_enabled(on);
        }
    }

    /// The latest framebuffer (`0x00RRGGBB`), when publishing is on and an engine runs.
    pub fn framebuffer(&self) -> Option<Vec<u32>> {
        self.lock_slot().engine.as_ref()?.framebuffer()
    }

    /// Changes each time the engine is replaced.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn set_latency_ms(&self, ms: f32) {
        self.latency_ms.store(ms.to_bits(), Ordering::Relaxed);
    }

    pub fn latency_ms(&self) -> f32 {
        f32::from_bits(self.latency_ms.load(Ordering::Relaxed))
    }

    /// The running engine's counters, if one runs. Takes the slot lock: not for the audio thread.
    pub(crate) fn engine_stats(&self) -> Option<Stats> {
        self.lock_slot().engine.as_ref().map(EngineHandle::stats)
    }

    /// The native DSP kernel gate's last decision, for perf.log.
    pub(crate) fn dsp_gate(&self) -> Option<String> {
        self.lock_slot().engine.as_ref().map(EngineHandle::dsp_gate)
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let slot = self.lock_slot();
        Snapshot {
            package: slot.package.clone(),
            status: slot.engine.as_ref().map(EngineHandle::status),
            error: slot.error.clone(),
            stats: slot.engine.as_ref().map(EngineHandle::stats),
        }
    }

    fn lock_slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock_handoff(&self) -> MutexGuard<'_, Handoff> {
        self.handoff.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Stop an engine on a helper thread: joining its worker can take a while.
fn stop_in_background(engine: EngineHandle) {
    let _stopper = std::thread::Builder::new().name("vxt-stop".into()).spawn(move || drop(engine));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::cast_possible_truncation, reason = "test indices are small")]

    use std::sync::atomic::AtomicBool;

    use super::*;

    /// A package that does not exist: the engine starts, and its worker reports that it cannot
    /// load, so no emulator boots. Enough to exercise the engine's lifetime.
    const MISSING: &str = "/nonexistent/vxt-lifetime-test.package";

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Dropping the plugin frees its hub, and stops the engine the hub holds: no thread or emulator
    /// outlives the instance.
    #[test]
    fn a_dropped_hub_is_freed_with_its_engine() {
        let hub = Arc::new(Hub::new());
        hub.set_package(Path::new(MISSING));
        hub.start_refresher();
        assert!(hub.has_engine());
        let weak = Arc::downgrade(&hub);
        hub.stop();
        drop(hub);
        assert!(weak.upgrade().is_none(), "the hub is still alive after its plugin was dropped");
    }

    /// The host deactivates the plugin and never activates it again: the engine is stopped once
    /// the grace period has passed, not kept for as long as the instance lives.
    #[test]
    fn a_parked_engine_is_stopped_after_the_grace_period() {
        let hub = Arc::new(Hub::new());
        hub.set_package(Path::new(MISSING));
        assert!(hub.has_engine(), "the engine started");
        hub.park_for(Duration::from_millis(300));
        assert!(hub.is_parked());
        std::thread::sleep(Duration::from_millis(50));
        assert!(hub.has_engine(), "the engine is kept during the grace period");
        wait_until("the parked engine to be released", || !hub.has_engine());
        hub.stop();
    }

    /// Activated again within the grace period: the same engine keeps running, and the pending
    /// release does not stop it.
    #[test]
    fn activation_within_the_grace_period_keeps_the_engine() {
        let hub = Arc::new(Hub::new());
        hub.set_package(Path::new(MISSING));
        hub.park_for(Duration::from_millis(100));
        hub.ensure_package(Path::new(MISSING));
        assert!(!hub.is_parked());
        std::thread::sleep(Duration::from_millis(300));
        assert!(hub.has_engine(), "the engine was released although the plugin is active");
        hub.stop();
    }
    use crate::midi::Relay;

    /// Two threads hammer the lifecycle-side accessors while the audio side relays note on/off
    /// pairs through a port swap. Every note-off must reach the engine's MIDI queue, in order, and
    /// no message may be lost.
    #[test]
    fn note_offs_survive_ui_contention_and_a_port_swap() {
        const PAIRS: usize = 200_000;
        let hub = Arc::new(Hub::new());
        let (first, mut tap) = AudioPort::with_midi_tap(4096);
        hub.offer_audio(first);

        let done = Arc::new(AtomicBool::new(false));
        let ui = {
            let hub = Arc::clone(&hub);
            let done = Arc::clone(&done);
            std::thread::Builder::new().name("vxt-test-ui".into()).spawn(move || {
                let mut reads = 0u64;
                while !done.load(Ordering::Relaxed) {
                    let _ = hub.snapshot();
                    let _ = hub.framebuffer();
                    let _ = hub.generation();
                    hub.set_latency_ms(1.0);
                    let _ = hub.latency_ms();
                    reads += 1;
                }
                reads
            }).expect("spawn the test UI thread")
        };

        let mut current: Option<AudioPort> = None;
        let mut relay = Relay::new();
        let mut expected: Vec<[u8; 3]> = Vec::with_capacity(PAIRS * 2);
        let mut received: Vec<[u8; 3]> = Vec::with_capacity(PAIRS * 2);
        let mut swapped = false;
        for i in 0..PAIRS {
            let note = (i % 128) as u8;
            let channel = (i % 16) as u8;
            let on = [0x90 | channel, note, 100];
            let off = [0x80 | channel, note, 0];
            relay.push(i as u64, on, 3);
            relay.push(i as u64, off, 3);
            expected.push(on);
            expected.push(off);
            if i % 64 == 0 {
                if !swapped && i > PAIRS / 2 {
                    // Mid-run the engine is replaced. The old port's queue is read out completely
                    // first; the relay carries on into the new port in order.
                    if let Some(port) = current.as_mut() {
                        relay.flush(port);
                    }
                    drain(&mut tap, &mut received);
                    let (second, tap2) = AudioPort::with_midi_tap(4096);
                    hub.offer_audio(second);
                    tap = tap2;
                    swapped = true;
                }
                if hub.exchange_audio(&mut current) {
                    relay.new_port();
                }
                if let Some(port) = current.as_mut() {
                    relay.flush(port);
                }
                drain(&mut tap, &mut received);
            }
        }
        // Flush the tail: the audio thread keeps running after the last push.
        for _ in 0..PAIRS {
            if let Some(port) = current.as_mut() {
                relay.flush(port);
            }
            drain(&mut tap, &mut received);
            if relay.pending() == 0 {
                break;
            }
        }
        done.store(true, Ordering::Relaxed);
        let reads = ui.join().expect("ui thread");
        assert!(reads > 0, "the UI side ran");
        assert!(swapped, "the port swap happened mid-run");
        assert_eq!(relay.overflows(), 0);
        assert_eq!(relay.pending(), 0);
        // Exact sequence: no message lost, none duplicated, none reordered, across the swap.
        assert_eq!(received.len(), expected.len());
        assert!(received == expected, "MIDI delivered out of order");
    }

    /// The host's save must return at once even while the engine is busy: here the engine slot is
    /// held by another thread for 400 ms, which is what a stalled or booting engine looks like.
    #[test]
    fn saved_state_map_returns_at_once_while_the_engine_is_busy() {
        use nih_plug::params::persist::PersistentField;

        use crate::state::{decode_base64, encode_base64, MachineState};

        let hub = Arc::new(Hub::new());
        let field = MachineState::new(Arc::clone(&hub));
        field.set(encode_base64(&[9u8; 64]));

        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let holder = {
            let hub = Arc::clone(&hub);
            std::thread::Builder::new().name("vxt-test-holder".into()).spawn(move || {
                let _slot = hub.lock_slot();
                locked_tx.send(()).expect("signal");
                std::thread::sleep(std::time::Duration::from_millis(400));
            }).expect("spawn the test holder thread")
        };
        locked_rx.recv().expect("the engine slot is held");

        let started = std::time::Instant::now();
        let text = PersistentField::map(&field, |t: &String| t.clone());
        let took = started.elapsed();
        holder.join().expect("holder");

        assert!(took < std::time::Duration::from_millis(1), "map took {took:?} while the engine was busy");
        assert_eq!(decode_base64(&text).expect("decode"), vec![9u8; 64]);
    }

    fn drain(tap: &mut vxt_engine::MidiTap, received: &mut Vec<[u8; 3]>) {
        while let Some((_, bytes, len)) = tap.pop() {
            assert_eq!(len, 3);
            received.push(bytes);
        }
    }
}
