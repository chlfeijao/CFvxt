//! VXT Emulator: an instrument that runs the user's own V-Synth XT OS package in the emulator
//! engine (`vxt-engine`) and plays its sound through the host.
//!
//! No Roland firmware, data or artwork is part of this crate. The package is read from a path the
//! user supplies (see [`config`]), and boot snapshots are cached only in the user's application
//! support folder.
//!
//! The audio callback never blocks or allocates: it queues MIDI for the engine, pulls frames from
//! the engine's ring and converts them to the host rate. Boot, snapshot load and resampler
//! construction happen in `initialize` or on the editor's thread.

mod config;
pub mod editor;
mod hub;
mod midi;
mod perf;
mod skin;
mod state;
mod threads;

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, EguiState};
use vxt_engine::{AudioPort, HostResampler, Options, ENGINE_RATE};

use crate::hub::Hub;

/// The editor window in logical points: the panel, fixed at 1040 x 606 at any display scale. The
/// host is always told this size, and the window opens at it, whatever a saved state holds.
pub const EDITOR_SIZE: (u32, u32) = (1040, 606);

/// Set the editor's size to [`EDITOR_SIZE`], whatever was loaded into it. A saved or older size
/// must not reach the host or the window. Never blocks, and runs off the audio thread.
pub fn pin_editor_size(state: &Arc<EguiState>) {
    if state.size() == EDITOR_SIZE {
        return;
    }
    if let Some(fixed) = Arc::into_inner(EguiState::from_size(EDITOR_SIZE.0, EDITOR_SIZE.1)) {
        <Arc<EguiState> as nih_plug::params::persist::PersistentField<'_, EguiState>>::set(state, fixed);
    }
}

/// The plugin. The engine runs in a [`Hub`] shared with the editor; it is started in `initialize`
/// and stopped when the plugin is dropped.
pub struct VxtEmulator {
    params: Arc<VxtParams>,
    hub: Arc<Hub>,
    /// The live engine port. Owned by the audio thread; replaced through the hub's handoff.
    audio: Option<AudioPort>,
    /// Carries the host's MIDI to `audio` in order, without losing any of it.
    relay: midi::Relay,
    resampler: Option<HostResampler>,
    scratch: Vec<[f32; 2]>,
    sample_rate: f64,
    /// Audio-callback timing, logged to `perf.log` (see `perf`).
    perf: Arc<perf::Perf>,
}


/// Persisted state: the package path (set from the editor or a state file) and the editor size.
/// The package is looked up in this order: the persisted path, the `VXT_PACKAGE` variable, then
/// the config file.
#[derive(Params)]
pub struct VxtParams {
    #[persist = "package-path"]
    pub package_path: Mutex<String>,
    /// The backlight colour of the panel's keys and readouts: `red` (default), `amber` or `green`.
    #[persist = "backlight"]
    pub backlight: Mutex<String>,
    /// The editor's size. Saved under a new key: the old `editor-state` key holds sizes from earlier
    /// builds (760 x 700, 760 x 600) and is no longer read. The size is pinned to [`EDITOR_SIZE`]
    /// whatever is loaded (see [`pin_editor_size`]).
    #[persist = "editor-state-v2"]
    pub editor_state: Arc<EguiState>,
    /// The emulator's state as a delta against the cached boot snapshot (base64). See `state`.
    #[persist = "machine-state"]
    pub machine_state: state::MachineState,
}

/// Cap logging at warnings for the whole process. The JIT's code generator (Cranelift) logs
/// every compiled function at info level, millions of lines per minute, which a host captures
/// and which stalls the engine thread.
fn quiet_logging() {
    if std::env::var_os("VXT_LOG_INFO").is_none() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

impl Default for VxtEmulator {
    fn default() -> Self {
        quiet_logging();
        let hub = Arc::new(Hub::new());
        Self {
            params: Arc::new(VxtParams {
                package_path: Mutex::new(String::new()),
                backlight: Mutex::new(String::new()),
                editor_state: EguiState::from_size(EDITOR_SIZE.0, EDITOR_SIZE.1),
                machine_state: state::MachineState::new(Arc::clone(&hub)),
            }),
            hub,
            audio: None,
            relay: midi::Relay::new(),
            perf: Arc::new(perf::Perf::default()),
            resampler: None,
            scratch: Vec::new(),
            sample_rate: ENGINE_RATE,
        }
    }
}

impl VxtEmulator {
    /// The package path from the persisted state, or the environment or config file.
    fn start_engine(&self) {
        let persisted = self.params.package_path.lock().map(|p| p.clone()).unwrap_or_default();
        match config::resolve_package(&persisted) {
            Some(package) => self.hub.ensure_package(&package),
            None => nih_log!("VXT Emulator: no package configured (set {} or config.txt)", config::PACKAGE_ENV),
        }
    }
}

impl Drop for VxtEmulator {
    fn drop(&mut self) {
        self.hub.stop();
    }
}

impl Plugin for VxtEmulator {
    const NAME: &'static str = "VXT Emulator";
    const VENDOR: &'static str = "VXT Emulator contributors";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::MidiCCs;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        pin_editor_size(&self.params.editor_state);
        let state = editor::State::new(Arc::clone(&self.hub), Arc::clone(&self.params));
        let inner = create_egui_editor(
            Arc::clone(&self.params.editor_state),
            state,
            editor::build,
            editor::update,
        )?;
        Some(Box::new(editor::Monitor::new(
            inner,
            Arc::clone(&self.hub),
            Arc::clone(&self.params.editor_state),
        )))
    }

    /// The host has stopped processing: take the state now, off the audio thread, so the save that
    /// follows finds the newest one. The engine is kept only for the grace period (see `Hub::park`).
    fn deactivate(&mut self) {
        self.hub.save_soon();
        self.hub.park();
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "frame counts and latencies are a few thousand frames"
    )]
    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = f64::from(buffer_config.sample_rate);
        let max_block = buffer_config.max_buffer_size as usize;
        self.scratch = vec![[0.0; 2]; max_block];
        self.resampler = if (self.sample_rate - ENGINE_RATE).abs() < 0.5 {
            None
        } else {
            match HostResampler::new(self.sample_rate, max_block) {
                Ok(r) => Some(r),
                Err(e) => {
                    nih_error!("VXT Emulator: cannot build the sample-rate converter: {e}");
                    return false;
                }
            }
        };
        self.start_engine();
        self.hub.start_refresher();
        self.perf.start_logger();
        // Latency: the frames the engine keeps queued ahead of the audio side, plus the converter.
        let fill = Options::default().target_fill_frames;
        let fill_host = (fill as f64 * self.sample_rate / ENGINE_RATE).round() as usize;
        let delay = self.resampler.as_ref().map_or(0, HostResampler::delay_frames);
        let latency = fill_host + delay;
        self.hub.set_latency_ms((latency as f64 * 1000.0 / self.sample_rate) as f32);
        context.set_latency_samples(latency as u32);
        true
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a host event time is a non-negative sample offset"
    )]
    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let t0 = std::time::Instant::now();
        // A new engine port is switched in here, between blocks. This never waits: if the hub is
        // busy the old port stays, and the MIDI below still reaches it. A new port releases the
        // notes that were held on the old one (see `Relay::new_port`).
        if self.hub.exchange_audio(&mut self.audio) {
            self.relay.new_port();
        }

        let t_exchange = t0.elapsed();
        // PANIC from the editor releases every note before this block's events are queued.
        if self.hub.take_all_notes_off() {
            self.relay.all_notes_off();
            self.hub.saved.clear_held();
        }

        // MIDI: every event is queued in order, stamped with its offset in engine frames from the
        // start of this block. Nothing is dropped here: the relay keeps what the engine refuses.
        let to_engine = ENGINE_RATE / self.sample_rate;
        let mut events = 0u64;
        while let Some(event) = context.next_event() {
            events += 1;
            if let Some((bytes, len)) = midi::encode(&event) {
                let offset = (f64::from(event.timing()) * to_engine) as u64;
                self.relay.push(offset, bytes, len);
                // Any MIDI changes the machine (a program change chooses the patch), so the next
                // refresh takes a new delta. Atomics only; the refresh itself runs elsewhere.
                self.hub.saved.note_change();
                self.hub.saved.note_midi(&bytes[..len]);
            }
        }
        if let Some(a) = self.audio.as_mut() {
            self.relay.flush(a);
        }

        let t_midi = t0.elapsed();
        // Audio: silence until the engine reports ready.
        let samples = buffer.samples();
        let n = samples.min(self.scratch.len());
        let ready = self.audio.as_ref().is_some_and(AudioPort::is_ready);
        match (ready, self.audio.as_mut()) {
            (true, Some(a)) => {
                let out = &mut self.scratch[..n];
                match self.resampler.as_mut() {
                    Some(r) => r.render(a, out),
                    None => {
                        a.pop_frames(out);
                    }
                }
            }
            _ => self.scratch[..n].fill([0.0; 2]),
        }

        let channels = buffer.as_slice();
        if let [left, right] = channels {
            for (i, frame) in self.scratch[..n].iter().enumerate() {
                left[i] = frame[0];
                right[i] = frame[1];
            }
            for i in n..samples {
                left[i] = 0.0;
                right[i] = 0.0;
            }
        }
        let total = t0.elapsed();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "block budget in ns")]
        let budget_ns = (f64::from(u32::try_from(samples).unwrap_or(u32::MAX)) / self.sample_rate * 1e9) as u64;
        #[allow(clippy::cast_possible_truncation, reason = "durations of one audio block fit u64 ns")]
        self.perf.record(&perf::Sample {
            start_ns: perf::ns_of(t0),
            block: samples as u64,
            budget_ns,
            total_ns: total.as_nanos() as u64,
            exchange_ns: t_exchange.as_nanos() as u64,
            midi_ns: t_midi.saturating_sub(t_exchange).as_nanos() as u64,
            render_ns: total.saturating_sub(t_midi).as_nanos() as u64,
            events,
        });
        ProcessStatus::KeepAlive
    }
}

impl ClapPlugin for VxtEmulator {
    const CLAP_ID: &'static str = "dev.vxt.emulator";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Runs the user's own V-Synth XT OS package in an emulator. No Roland firmware or data is included.");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for VxtEmulator {
    const VST3_CLASS_ID: [u8; 16] = *b"VXTEmulatorXT001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

nih_export_clap!(VxtEmulator);
nih_export_vst3!(VxtEmulator);

#[cfg(test)]
mod tests {
    use super::*;
    use nih_plug::params::persist::PersistentField;

    /// A size left behind by an older build (760 x 700) is replaced, and the editor reports the
    /// fixed panel size at any display scale.
    #[test]
    fn a_stale_persisted_editor_size_is_pinned_to_the_panel_size() {
        let params = VxtEmulator::default().params.clone();
        let stale = Arc::into_inner(EguiState::from_size(760, 700)).expect("unshared");
        <Arc<EguiState> as PersistentField<'_, EguiState>>::set(&params.editor_state, stale);
        assert_eq!(params.editor_state.size(), (760, 700), "the stale size was loaded");

        pin_editor_size(&params.editor_state);
        assert_eq!(params.editor_state.size(), EDITOR_SIZE);
    }

    #[test]
    fn the_default_editor_size_is_the_panel_size() {
        let params = VxtEmulator::default().params.clone();
        assert_eq!(params.editor_state.size(), EDITOR_SIZE);
    }
}
