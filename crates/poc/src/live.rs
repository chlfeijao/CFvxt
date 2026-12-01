//! Live mode: the machine paced to the display and to the DSP audio stream, with the computer
//! keyboard acting as a MIDI keyboard on SCI channel 1.
//!
//! The audio path is the one `--irl 13:P --dma-latency P` enables: IRL 13 raises the audio
//! interrupt and the DMAC copies each 1024-byte block (32 sample frames of eight 32-bit slots)
//! to area 1. Slots 4 and 5 carry the stereo voice output; the other slots are ignored.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::Result;
use frontend::{App, AudioOut, Input, KeyCode};
use machine::Machine;
use vxt_engine::setup::enable_audio;

use crate::Framebuffer;

/// Integer scale of the window relative to the framebuffer.
const WINDOW_SCALE: u32 = 3;
/// Sample rate of the DSP output in Hz.
const SAMPLE_RATE: u32 = 44_100;
/// Bytes per DSP block.
const BLOCK_BYTES: usize = 1024;
/// Bytes per sample frame (eight 32-bit slots).
const FRAME_BYTES: usize = 32;
const LEFT_SLOT: usize = 4;
const RIGHT_SLOT: usize = 5;
/// Full-scale value of a DSP sample word.
const FULL_SCALE: f32 = 268_435_456.0;
/// Full scale of a DSP output word: a 24-bit sample in the top bits of the 32-bit word.
const DSP_FULL_SCALE: f32 = 2_147_483_648.0;
/// CPU cycles between audio drains (about 0.8 ms of emulated time at 240 MHz).
const CHUNK_CYCLES: u64 = 200_000;
/// Emulated CPU clock of the XT in cycles per second, the real-time reference of the benchmark.
const CPU_HZ: f64 = 240_000_000.0;
/// Stereo frames kept queued ahead of the sound card: 100 ms.
const TARGET_FRAMES: usize = SAMPLE_RATE as usize / 10;
/// Wall-time budget for the emulation run inside one display frame.
const FRAME_BUDGET: Duration = Duration::from_millis(14);
/// Cycles between progress lines while skipping ahead.
const SKIP_REPORT_CYCLES: u64 = 1_000_000_000;
/// The keyboard octave moves within this many octaves of middle C.
const OCTAVE_RANGE: i32 = 4;
/// MIDI note number of middle C (C4).
const MIDDLE_C: i32 = 60;

/// Settings for live mode, taken from the command line.
pub struct Options {
    /// Model name for the window title.
    pub model: &'static str,
    /// V-Synth OS version for the window title.
    pub os: String,
    /// Display framebuffer in VRAM.
    pub fb: Framebuffer,
    /// CPU cycles to run headless before the window opens (or the benchmark starts).
    pub skip: u64,
    /// Audio interrupt period in machine steps.
    pub audio_period: u64,
    /// Headless benchmark length in seconds; `None` opens the window.
    pub bench_secs: Option<f64>,
    /// Benchmark with a three-note chord held instead of a single note.
    pub bench_chord: bool,
}

/// Destination for stereo audio: the sound card, or a stand-in for the benchmark.
trait Sink {
    /// Queue interleaved stereo samples (L, R, L, R, ...).
    fn push(&mut self, interleaved: &[f32]);
    /// Stereo frames queued and not yet played.
    fn queued_frames(&mut self) -> usize;
}

impl Sink for AudioOut {
    fn push(&mut self, interleaved: &[f32]) {
        AudioOut::push(self, interleaved);
    }

    fn queued_frames(&mut self) -> usize {
        AudioOut::queued_frames(self)
    }
}

/// Stand-in for the sound card in the benchmark: the queue drains at the sample rate.
struct VirtualSink {
    frames: f64,
    at: Instant,
}

impl VirtualSink {
    fn new() -> Self {
        Self { frames: 0.0, at: Instant::now() }
    }

    fn drain(&mut self) {
        let now = Instant::now();
        let played = now.duration_since(self.at).as_secs_f64() * f64::from(SAMPLE_RATE);
        self.frames = (self.frames - played).max(0.0);
        self.at = now;
    }
}

impl Sink for VirtualSink {
    #[allow(clippy::cast_precision_loss, reason = "frame counts stay far below 2^52")]
    fn push(&mut self, interleaved: &[f32]) {
        self.drain();
        self.frames += (interleaved.len() / 2) as f64;
    }

    fn queued_frames(&mut self) -> usize {
        self.drain();
        self.frames as usize
    }
}

/// Counters snapshot used to compute the rates shown once per second.
#[derive(Clone, Copy)]
struct Mark {
    at: Instant,
    steps: u64,
    busy: Duration,
}

/// The emulated machine plus the live-mode state around it.
struct Live {
    m: Machine,
    /// Captured DMA bytes that do not yet make a whole sample frame.
    pending: Vec<u8>,
    /// Keys down at the previous display frame, for press and release edges.
    keys_prev: HashSet<KeyCode>,
    /// MIDI note currently sounding for each held key.
    sounding: HashMap<KeyCode, u8>,
    /// Keyboard octave offset from middle C.
    octave: i32,
    /// DSP audio bytes drained so far.
    audio_bytes: u64,
    /// Display frames that began with an empty sink (the device had nothing to play).
    underruns: u64,
    /// Largest absolute sample converted so far.
    peak: f32,
    /// Non-zero stereo samples converted so far.
    nonzero: u64,
    /// Wall time spent inside machine steps.
    busy: Duration,
    mark: Mark,
    /// Machine steps per wall second, over the last second.
    wall_mips: f64,
    /// Machine steps per second of busy time, over the last second.
    busy_mips: f64,
}

impl Live {
    fn new(m: Machine) -> Self {
        let mark = Mark { at: Instant::now(), steps: m.steps, busy: Duration::ZERO };
        Self {
            m,
            pending: Vec::new(),
            keys_prev: HashSet::new(),
            sounding: HashMap::new(),
            octave: 0,
            audio_bytes: 0,
            underruns: 0,
            peak: 0.0,
            nonzero: 0,
            busy: Duration::ZERO,
            mark,
            wall_mips: 0.0,
            busy_mips: 0.0,
        }
    }

    /// Run until the cycle clock reaches `target` and add the time taken to the busy clock.
    fn run_until(&mut self, target: u64) {
        let start = Instant::now();
        self.m.run_cycles(target);
        self.busy += start.elapsed();
    }

    /// Send MIDI bytes into SCI channel 1 (MIDI IN).
    fn send_midi(&mut self, bytes: &[u8]) {
        self.m.board.soc.serial_rx_push(1, bytes);
    }

    /// Run headless with the audio discarded, printing progress every `SKIP_REPORT_CYCLES`.
    fn skip(&mut self, cycles: u64) {
        let start = Instant::now();
        let target = self.m.cycles + cycles;
        let mut next_report = self.m.cycles + SKIP_REPORT_CYCLES;
        while self.m.cycles < target {
            let end = (self.m.cycles + CHUNK_CYCLES).min(target);
            self.run_until(end);
            self.m.board.audio_capture.clear();
            if self.m.cycles >= next_report {
                eprintln!(
                    "skip: {} cycles, pc={:08x}, {:.1} s wall",
                    self.m.cycles,
                    self.m.cpu.pc,
                    start.elapsed().as_secs_f64()
                );
                next_report = self.m.cycles + SKIP_REPORT_CYCLES;
            }
        }
        if cycles > 0 {
            eprintln!("skip: done at {} cycles, pc={:08x}", self.m.cycles, self.m.cpu.pc);
        }
    }

    /// Convert the DMA bytes captured since the last drain and queue them on `sink`.
    fn drain_audio<S: Sink>(&mut self, sink: &mut S) {
        if self.m.board.dsp_enabled {
            self.drain_dsp(sink);
            return;
        }
        let bytes = std::mem::take(&mut self.m.board.audio_capture);
        if bytes.is_empty() {
            return;
        }
        self.audio_bytes += bytes.len() as u64;
        self.pending.extend_from_slice(&bytes);
        let whole = self.pending.len() / FRAME_BYTES * FRAME_BYTES;
        if whole == 0 {
            return;
        }
        let mut out = Vec::with_capacity(whole / FRAME_BYTES * 2);
        for frame in self.pending[..whole].chunks_exact(FRAME_BYTES) {
            for slot in [LEFT_SLOT, RIGHT_SLOT] {
                let sample = slot_sample(frame, slot);
                self.peak = self.peak.max(sample.abs());
                if sample.abs() > 0.0 {
                    self.nonzero += 1;
                }
                out.push(sample);
            }
        }
        self.pending.drain(..whole);
        sink.push(&out);
    }

    /// Queue the DSP's stereo output frames captured since the last drain.
    fn drain_dsp<S: Sink>(&mut self, sink: &mut S) {
        let frames = self.m.board.dsp.take_capture();
        if frames.is_empty() {
            return;
        }
        // Counted in pre-DSP frame bytes (8 slots x 4) so the block rate means the same in both paths.
        self.audio_bytes += (frames.len() * FRAME_BYTES) as u64;
        let mut out = Vec::with_capacity(frames.len() * 2);
        for [l, r] in frames {
            for word in [l, r] {
                #[allow(clippy::cast_precision_loss, reason = "a 32-bit sample is converted to f32 with a bounded error")]
                let sample = (word as f32 / DSP_FULL_SCALE).clamp(-1.0, 1.0);
                self.peak = self.peak.max(sample.abs());
                if sample != 0.0 {
                    self.nonzero += 1;
                }
                out.push(sample);
            }
        }
        sink.push(&out);
    }

    /// Emulate one display frame: run chunks until the sink holds 100 ms of audio or the wall
    /// budget is spent, draining and converting the audio after every chunk.
    fn pump<S: Sink>(&mut self, sink: &mut S) {
        let start = Instant::now();
        if sink.queued_frames() == 0 {
            self.underruns += 1;
        }
        loop {
            let target = self.m.cycles + CHUNK_CYCLES;
            self.run_until(target);
            self.drain_audio(sink);
            if sink.queued_frames() >= TARGET_FRAMES || start.elapsed() >= FRAME_BUDGET {
                break;
            }
        }
    }

    /// Turn the keyboard into MIDI on channel 1: the A row is a piano from C4, Z and X shift the
    /// octave. Note-on and note-off are sent on key edges only.
    // TODO: map the number keys 1..=8 to the panel buttons.
    fn midi(&mut self, keys: &HashSet<KeyCode>) {
        let released: Vec<KeyCode> = self.keys_prev.difference(keys).copied().collect();
        for key in released {
            if let Some(note) = self.sounding.remove(&key) {
                self.send_midi(&[0x80, note, 0x40]);
            }
        }
        let pressed: Vec<KeyCode> = keys.difference(&self.keys_prev).copied().collect();
        for key in pressed {
            match key {
                KeyCode::KeyZ => self.octave = (self.octave - 1).max(-OCTAVE_RANGE),
                KeyCode::KeyX => self.octave = (self.octave + 1).min(OCTAVE_RANGE),
                _ => {
                    let Some(semitone) = piano_semitone(key) else {
                        continue;
                    };
                    let Ok(note) = u8::try_from(MIDDLE_C + 12 * self.octave + semitone) else {
                        continue;
                    };
                    if let Some(old) = self.sounding.insert(key, note) {
                        self.send_midi(&[0x80, old, 0x40]);
                    }
                    self.send_midi(&[0x90, note, 0x64]);
                }
            }
        }
        self.keys_prev.clone_from(keys);
    }

    /// Recompute the per-second rates once a second.
    fn update_rates(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.mark.at).as_secs_f64();
        if dt < 1.0 {
            return;
        }
        let steps = self.m.steps - self.mark.steps;
        let busy = self.busy.saturating_sub(self.mark.busy).as_secs_f64();
        self.wall_mips = mega_per_second(steps, dt);
        self.busy_mips = if busy > 0.0 { mega_per_second(steps, busy) } else { 0.0 };
        self.mark = Mark { at: now, steps: self.m.steps, busy: self.busy };
    }
}

/// Semitones above C4 for the A-row piano keys, or `None` for other keys.
const fn piano_semitone(key: KeyCode) -> Option<i32> {
    Some(match key {
        KeyCode::KeyA => 0,
        KeyCode::KeyW => 1,
        KeyCode::KeyS => 2,
        KeyCode::KeyE => 3,
        KeyCode::KeyD => 4,
        KeyCode::KeyF => 5,
        KeyCode::KeyT => 6,
        KeyCode::KeyG => 7,
        KeyCode::KeyY => 8,
        KeyCode::KeyH => 9,
        KeyCode::KeyU => 10,
        KeyCode::KeyJ => 11,
        KeyCode::KeyK => 12,
        KeyCode::KeyO => 13,
        KeyCode::KeyL => 14,
        _ => return None,
    })
}

/// Sample `slot` of one 32-byte frame as a float in `[-1, 1]`.
#[allow(clippy::cast_precision_loss, reason = "a 32-bit sample is converted to f32 with a bounded error")]
fn slot_sample(frame: &[u8], slot: usize) -> f32 {
    let i = slot * 4;
    let word = i32::from_le_bytes([frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]);
    (word as f32 / FULL_SCALE).clamp(-1.0, 1.0)
}

#[allow(clippy::cast_precision_loss, reason = "counts stay far below 2^52")]
fn per_second(count: u64, secs: f64) -> f64 {
    count as f64 / secs
}

fn mega_per_second(count: u64, secs: f64) -> f64 {
    per_second(count, secs) / 1e6
}

#[allow(clippy::cast_precision_loss, reason = "millisecond values stay far below 2^52")]
fn queued_ms(frames: usize) -> f64 {
    frames as f64 * 1000.0 / f64::from(SAMPLE_RATE)
}

/// The window: steps the machine once per display frame and draws its framebuffer.
struct LiveApp {
    live: Live,
    audio: AudioOut,
    fb: Framebuffer,
    model: &'static str,
    os: String,
}

impl App for LiveApp {
    fn size(&self) -> (u32, u32) {
        (self.fb.width as u32, self.fb.height as u32)
    }

    fn frame(&mut self, fb: &mut [u32], input: &Input) {
        self.live.midi(&input.keys_down);
        self.live.pump(&mut self.audio);
        self.live.m.board.video.render(fb, self.fb.width, self.fb.height, self.fb.base, self.fb.stride);
        self.live.update_rates();
    }

    fn title(&self) -> String {
        let live = &self.live;
        format!(
            "poc - {} - OS {} - {} steps - {:.1} MIPS wall, {:.1} MIPS busy - audio queue {:.0} ms - underruns {} - octave {:+}",
            self.model,
            self.os,
            live.m.steps,
            live.wall_mips,
            live.busy_mips,
            queued_ms(self.audio.queued_frames()),
            live.underruns,
            live.octave
        )
    }
}

/// Enable audio, skip ahead, then run the headless benchmark or open the window.
///
/// # Errors
/// Fails if the audio device cannot be opened or the window cannot be created.
pub fn run(mut m: Machine, opts: Options) -> Result<()> {
    enable_audio(&mut m, opts.audio_period);
    let mut live = Live::new(m);
    live.skip(opts.skip);
    if let Some(secs) = opts.bench_secs {
        bench(&mut live, Duration::from_secs_f64(secs), opts.bench_chord);
        return Ok(());
    }
    let audio = AudioOut::open(SAMPLE_RATE)?;
    if audio.sample_rate() != SAMPLE_RATE {
        eprintln!("warning: audio device runs at {} Hz; samples are not resampled", audio.sample_rate());
    }
    let app = LiveApp { live, audio, fb: opts.fb, model: opts.model, os: opts.os };
    frontend::run(app, WINDOW_SCALE)
}

/// Run the emulation flat out for `duration` of wall time, without a window or a sound device.
/// The virtual sound card drains at the sample rate, so a chunk that starts with an empty queue
/// counts as an underrun. The reported emulated speed is the rate the machine can sustain, which
/// is what the real-time factor is measured against.
fn bench(live: &mut Live, duration: Duration, chord: bool) {
    let mut sink = VirtualSink::new();
    let irl_before: Vec<(u64, u64, u64)> = live.m.board.irl_sources.iter().map(|s| (s.raised, s.acked, s.missed)).collect();
    let (cycles0, steps0, skipped0, busy0, bytes0, under0, nonzero0) =
        (live.m.cycles, live.m.steps, live.m.skipped_cycles, live.busy, live.audio_bytes, live.underruns, live.nonzero);
    let jit0 = live.m.jit_stats().unwrap_or_default();
    // Notes at the start show whether the emulated keyboard path reaches the voices.
    let notes: &[u8] = if chord { &[0x3c, 0x40, 0x43] } else { &[0x3c] };
    for &note in notes {
        live.send_midi(&[0x90, note, 0x64]);
    }

    let start = Instant::now();
    while start.elapsed() < duration {
        if sink.queued_frames() == 0 {
            live.underruns += 1;
        }
        let target = live.m.cycles + CHUNK_CYCLES;
        live.run_until(target);
        live.drain_audio(&mut sink);
    }
    let secs = start.elapsed().as_secs_f64();
    let cycles = live.m.cycles - cycles0;
    let steps = live.m.steps - steps0;
    let skipped = live.m.skipped_cycles - skipped0;
    let busy = live.busy.saturating_sub(busy0).as_secs_f64();
    let blocks = (live.audio_bytes - bytes0) / BLOCK_BYTES as u64;
    let cycles_per_s = per_second(cycles, secs);

    eprintln!("\nlive bench: {secs:.2} s wall, {cycles} cycles ({skipped} skipped), {steps} steps executed");
    eprintln!(
        "  emulated speed: {:.1} M cycles/s = {:.2}x real time; {:.1} M instructions/s executed ({:.0}% of wall busy)",
        cycles_per_s / 1e6,
        cycles_per_s / CPU_HZ,
        mega_per_second(steps, secs),
        busy / secs * 100.0
    );
    if let Some(j) = live.m.jit_stats() {
        let block_steps = j.block_steps - jit0.block_steps;
        eprintln!(
            "  jit: {} block runs ({:.2} steps each) covering {:.1}% of the bench steps, {} interpreter steps; {} blocks compiled, {} invalidated, {} flushes (whole run)",
            j.runs - jit0.runs,
            crate::percent(block_steps, (j.runs - jit0.runs).max(1)) / 100.0,
            crate::percent(block_steps, steps.max(1)),
            j.fallback_steps - jit0.fallback_steps,
            j.compiled,
            j.invalidated,
            j.flushes
        );
    }
    eprintln!(
        "  audio: {:.0} DMA blocks/s (real time {:.0}, 3x target {:.0}); underruns {}",
        per_second(blocks, secs),
        f64::from(SAMPLE_RATE) / 32.0,
        3.0 * f64::from(SAMPLE_RATE) / 32.0,
        live.underruns - under0
    );
    for (s, (raised0, acked0, missed0)) in live.m.board.irl_sources.iter().zip(irl_before) {
        eprintln!(
            "  irl level {} (period {} cycles): raised {}, acked {}, missed {}",
            s.level,
            s.period_steps,
            s.raised - raised0,
            s.acked - acked0,
            s.missed - missed0
        );
    }
    eprintln!(
        "  {} sent at start: {} non-zero stereo samples, peak {:.4}",
        if chord { "chord C4 E4 G4" } else { "note 3c (C4)" },
        if live.nonzero > nonzero0 { "yes" } else { "no" },
        live.peak
    );
}
