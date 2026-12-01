//! Engine integration tests.
//!
//! The XT test needs the user's own package, which is not in the repository. Set `VSYNTH_XT_ZIP` to
//! the ZIP path to run it; without it, the test prints a skip note and passes. The failure-path
//! test needs no package.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use vxt_engine::{AudioPort, Config, Engine, PanelInput, Status, Switch};

/// Frames per second the engine delivers.
const RATE: usize = 44_100;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vxt-engine-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Pull `frames` frames, sleeping when the ring is short, up to `timeout`.
fn collect(audio: &mut AudioPort, frames: usize, timeout: Duration) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(frames);
    let deadline = Instant::now() + timeout;
    let mut block = vec![[0.0f32; 2]; 512];
    while out.len() < frames && Instant::now() < deadline {
        let want = (frames - out.len()).min(block.len());
        let n = audio.pop_frames(&mut block[..want]);
        out.extend_from_slice(&block[..n]);
        if n < want {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    out
}

/// Pull audio at the real-time rate for `wall`, as a host does, so emulated time and wall time
/// advance together (inputs sent meanwhile land at the matching emulated moment).
fn play_paced(audio: &mut AudioPort, wall: Duration) {
    let start = Instant::now();
    let mut block = [[0.0f32; 2]; 512];
    let mut pulled = 0u64;
    while start.elapsed() < wall {
        let _ = audio.pop_frames(&mut block);
        pulled += block.len() as u64;
        let due = Duration::from_secs_f64(pulled as f64 / f64::from(RATE as u32));
        if let Some(wait) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
    }
}

#[allow(clippy::cast_precision_loss, reason = "frame counts stay far below 2^52")]
fn rms(frames: &[[f32; 2]]) -> f64 {
    if frames.is_empty() {
        return 0.0;
    }
    let sum: f64 = frames.iter().flat_map(|f| f.iter()).map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / (2.0 * frames.len() as f64)).sqrt()
}

#[test]
fn missing_package_reports_failure_without_audio() {
    let mut engine = Engine::start(Config::new("/nonexistent/VSYNTH.zip", scratch_dir("missing"))).expect("spawn");
    let status = engine.wait_ready(Duration::from_secs(30));
    assert!(matches!(status, Status::Failed(_)), "expected Failed, got {status:?}");
    let mut audio = engine.take_audio().expect("audio port");
    assert!(!audio.is_ready());
    let mut block = [[1.0f32; 2]; 64];
    assert_eq!(audio.pop_frames(&mut block), 0);
    assert!(block.iter().all(|f| *f == [0.0, 0.0]), "a failed engine must not produce sound");
}

#[test]
fn xt_package_boots_caches_and_plays() {
    let Some(zip) = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from) else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let cache = scratch_dir("xt");

    // First start: no snapshot yet, so the package is booted and the snapshot written.
    let t0 = Instant::now();
    let mut engine = Engine::start(Config::new(&zip, &cache)).expect("spawn");
    let status = engine.wait_ready(Duration::from_mins(15));
    let boot = t0.elapsed();
    let Status::Ready { from_cache, .. } = status else { panic!("not ready: {status:?}") };
    assert!(!from_cache, "a fresh cache directory must boot");
    eprintln!("first start (boot to play screen): {:.2} s", boot.as_secs_f64());

    let mut audio = engine.take_audio().expect("audio port");
    // Note on before the pre-roll ends: the engine holds it until the audio side starts.
    assert!(audio.send_midi(audio.consumed(), &[0x90, 60, 100]));
    let gate = Instant::now();
    while !audio.is_ready() {
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("audio gate open after {:.2} s", gate.elapsed().as_secs_f64());
    let t_play = Instant::now();
    // The first seconds include the JIT compiling the note's code path (about 2 s), so the check uses the last four.
    let held = collect(&mut audio, 8 * RATE, Duration::from_mins(4));
    assert_eq!(held.len(), 8 * RATE, "engine delivered too little audio");
    assert!(t_play.elapsed() < Duration::from_mins(2));
    let s = engine.stats();
    eprintln!("stats: produced {} underrun_frames {} cycles {} skipped {} dropped_midi {}", s.produced_frames, s.underrun_frames, s.cycles, s.skipped_cycles, s.dropped_midi);
    let last_two = &held[held.len() - 4 * RATE..];
    let peak = last_two.iter().flat_map(|f| f.iter()).fold(0.0f32, |p, &s| p.max(s.abs()));
    assert!(peak.is_finite() && peak > 0.001, "held note should be audible, peak {peak}");
    assert!(last_two.iter().any(|f| f[0] != 0.0) && last_two.iter().any(|f| f[1] != 0.0), "stereo output");
    let held_rms = rms(&held[held.len() - RATE / 2..]);
    eprintln!("held note: peak {peak:.4}, rms of last 0.5 s {held_rms:.4}");

    // Note off, then the tail must decay.
    assert!(audio.send_midi(audio.consumed(), &[0x80, 60, 0x40]));
    let tail = collect(&mut audio, 4 * RATE, Duration::from_mins(2));
    assert_eq!(tail.len(), 4 * RATE);
    let early = rms(&tail[..RATE / 4]);
    let late = rms(&tail[tail.len() - RATE / 4..]);
    eprintln!("after note off: rms {early:.4} in the first 0.25 s, {late:.5} in the last 0.25 s");
    // The patch releases slowly; a sounding note that stopped being held falls well below its level.
    assert!(late < early * 0.8, "the note should decay: early {early:.4}, late {late:.5}");
    drop(audio);
    drop(engine);

    // Second start: the snapshot is loaded and must be much faster than booting.
    let t1 = Instant::now();
    let engine = Engine::start(Config::new(&zip, &cache)).expect("spawn");
    let status = engine.wait_ready(Duration::from_mins(15));
    let load = t1.elapsed();
    let Status::Ready { from_cache, .. } = status else { panic!("not ready on reload: {status:?}") };
    assert!(from_cache, "second start must load the cached snapshot");
    eprintln!("second start (snapshot load): {:.2} s", load.as_secs_f64());
    assert!(load < boot, "loading the snapshot ({load:?}) should beat booting ({boot:?})");
    let _ = std::fs::remove_dir_all(&cache);
}

/// Write a 320x240 framebuffer (`0x00RRGGBB` words) as a PNG.
fn write_png(path: &std::path::Path, framebuffer: &[u32]) {
    let file = std::fs::File::create(path).expect("create png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 320, 240);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    let rgb: Vec<u8> = framebuffer
        .iter()
        .take(320 * 240)
        .flat_map(|w| {
            let [_, r, g, b] = w.to_be_bytes();
            [r, g, b]
        })
        .collect();
    writer.write_image_data(&rgb).expect("png data");
}

/// Tap the OSC1 tab on the bottom row through the panel input and expect the LCD to change there.
/// The before and after PNGs go to `VSYNTH_TOUCH_OUT` when it is set.
#[test]
fn xt_touch_on_osc1_tab_changes_the_lcd() {
    let Some(zip) = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from) else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let cache = std::env::var_os("VSYNTH_TOUCH_CACHE").map_or_else(|| scratch_dir("touch"), PathBuf::from);
    let mut engine = Engine::start(Config::new(&zip, &cache)).expect("spawn");
    let status = engine.wait_ready(Duration::from_mins(15));
    assert!(matches!(status, Status::Ready { .. }), "not ready: {status:?}");
    engine.set_framebuffer_enabled(true);
    // The worker runs the machine only as fast as the audio side takes frames, so the test drains
    // audio while it waits, as the host does.
    let mut audio = engine.take_audio().expect("audio port");
    let gate = Instant::now();
    while !audio.is_ready() && gate.elapsed() < Duration::from_mins(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(audio.is_ready(), "the audio side never became ready");
    play_paced(&mut audio, Duration::from_secs(1));
    let before = engine.framebuffer().expect("framebuffer");

    // Pixel (50, 226) is the centre of the OSC1 tab. Press for 300 ms of play, then lift.
    assert!(engine.send_panel_input(PanelInput::Touch { x: 50, y: 226, down: true }));
    play_paced(&mut audio, Duration::from_millis(300));
    assert!(engine.send_panel_input(PanelInput::Touch { x: 50, y: 226, down: false }));
    play_paced(&mut audio, Duration::from_millis(1500));
    let after = engine.framebuffer().expect("framebuffer");

    if let Some(dir) = std::env::var_os("VSYNTH_TOUCH_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).expect("output dir");
        write_png(&dir.join("osc1_before.png"), &before);
        write_png(&dir.join("osc1_after.png"), &after);
    }
    // The tab row is y 215..240. Other parts of the screen can animate, so only the tab row counts.
    let tab_row = |fb: &[u32]| fb[215 * 320..240 * 320].to_vec();
    assert_ne!(tab_row(&before), tab_row(&after), "the OSC1 tap did not change the tab row");
}

/// The framebuffer rectangle `x0..x1` by `y0..y1`, row by row.
fn region(fb: &[u32], (x0, y0, x1, y1): (usize, usize, usize, usize)) -> Vec<u32> {
    (y0..y1).flat_map(|y| fb[y * 320 + x0..y * 320 + x1].to_vec()).collect()
}

/// Taps through the panel switches, as the plugin's buttons send them. ENTER opens the PATCH List
/// and EXIT closes it; INC and DEC step the patch number, which is shown in the box at (88, 18).
/// The title text and the number box are the only parts compared, since the rest of the screen
/// animates. The before and after PNGs go to `VSYNTH_SWITCH_OUT` when it is set.
#[test]
fn xt_switches_open_close_the_patch_list_and_step_the_patch_number() {
    let Some(zip) = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from) else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let cache = std::env::var_os("VSYNTH_TOUCH_CACHE").map_or_else(|| scratch_dir("switch"), PathBuf::from);
    let mut engine = Engine::start(Config::new(&zip, &cache)).expect("spawn");
    let status = engine.wait_ready(Duration::from_mins(15));
    assert!(matches!(status, Status::Ready { .. }), "not ready: {status:?}");
    engine.set_framebuffer_enabled(true);
    let mut audio = engine.take_audio().expect("audio port");
    let gate = Instant::now();
    while !audio.is_ready() && gate.elapsed() < Duration::from_mins(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(audio.is_ready(), "the audio side never became ready");
    play_paced(&mut audio, Duration::from_secs(1));
    let title = (0, 0, 90, 12);
    let number = (88, 18, 134, 56);
    let start = engine.framebuffer().expect("framebuffer");

    assert!(engine.send_panel_input(PanelInput::Tap { switch: Switch::Enter }));
    play_paced(&mut audio, Duration::from_secs(1));
    let list = engine.framebuffer().expect("framebuffer");

    assert!(engine.send_panel_input(PanelInput::Tap { switch: Switch::Exit }));
    play_paced(&mut audio, Duration::from_secs(1));
    let closed = engine.framebuffer().expect("framebuffer");

    assert!(engine.send_panel_input(PanelInput::Tap { switch: Switch::Inc }));
    play_paced(&mut audio, Duration::from_secs(1));
    let stepped = engine.framebuffer().expect("framebuffer");

    assert!(engine.send_panel_input(PanelInput::Tap { switch: Switch::Dec }));
    play_paced(&mut audio, Duration::from_secs(1));
    let back = engine.framebuffer().expect("framebuffer");

    if let Some(dir) = std::env::var_os("VSYNTH_SWITCH_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).expect("output dir");
        for (name, fb) in [("start", &start), ("list", &list), ("closed", &closed), ("inc", &stepped)] {
            write_png(&dir.join(format!("{name}.png")), fb);
        }
    }
    assert_ne!(region(&start, title), region(&list, title), "ENTER did not open the PATCH List");
    assert_eq!(region(&start, title), region(&closed, title), "EXIT did not close the PATCH List");
    assert_ne!(region(&start, number), region(&stepped, number), "INC did not change the patch number");
    assert_eq!(region(&start, number), region(&back, number), "DEC did not return the patch number");
}

/// Start the XT package named by `VSYNTH_XT_ZIP`, wait until it is ready and let it play for a
/// second. `None` when the variable is not set.
fn start_xt(name: &str) -> Option<(vxt_engine::EngineHandle, AudioPort)> {
    let zip = std::env::var_os("VSYNTH_XT_ZIP").map(PathBuf::from)?;
    let cache = std::env::var_os("VSYNTH_TOUCH_CACHE").map_or_else(|| scratch_dir(name), PathBuf::from);
    let mut engine = Engine::start(Config::new(&zip, &cache)).expect("spawn");
    let status = engine.wait_ready(Duration::from_mins(15));
    assert!(matches!(status, Status::Ready { .. }), "not ready: {status:?}");
    engine.set_framebuffer_enabled(true);
    let mut audio = engine.take_audio().expect("audio port");
    let gate = Instant::now();
    while !audio.is_ready() && gate.elapsed() < Duration::from_mins(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(audio.is_ready(), "the audio side never became ready");
    play_paced(&mut audio, Duration::from_secs(1));
    Some((engine, audio))
}

/// The value dial sends encoder packets: one detent up moves PATCH PLAY from 001 to 002, three up
/// and three down return it. The patch number box is compared.
#[test]
fn xt_value_dial_steps_the_patch_number_with_encoder_packets() {
    let Some((engine, mut audio)) = start_xt("dial") else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let number = (88, 18, 134, 56);
    let start = engine.framebuffer().expect("framebuffer");

    assert!(engine.send_panel_input(PanelInput::Dial { steps: 3 }));
    play_paced(&mut audio, Duration::from_secs(1));
    let up = engine.framebuffer().expect("framebuffer");

    assert!(engine.send_panel_input(PanelInput::Dial { steps: -3 }));
    play_paced(&mut audio, Duration::from_secs(1));
    let back = engine.framebuffer().expect("framebuffer");

    if let Some(dir) = std::env::var_os("VSYNTH_KNOB_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).expect("output dir");
        for (name, fb) in [("dial_start", &start), ("dial_up3", &up), ("dial_back", &back)] {
            write_png(&dir.join(format!("{name}.png")), fb);
        }
    }
    assert_ne!(region(&start, number), region(&up, number), "three detents up did not change the patch number");
    assert_eq!(region(&start, number), region(&back, number), "three detents down did not return the patch number");
}

/// An edit knob changes a parameter on the page: on the OSC1 Pitch page, knob 1 (LCD number 1) turns
/// the Pitch value shown under the first knob. The page is opened by touching the OSC1 tab, then the
/// Pitch tab, as the screen does.
#[test]
fn xt_edit_knob_changes_the_pitch_value_on_the_pitch_page() {
    let Some((engine, mut audio)) = start_xt("knob") else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let tap_pixel = |engine: &vxt_engine::EngineHandle, audio: &mut AudioPort, x: u16, y: u16| {
        assert!(engine.send_panel_input(PanelInput::Touch { x, y, down: true }));
        play_paced(audio, Duration::from_millis(300));
        assert!(engine.send_panel_input(PanelInput::Touch { x, y, down: false }));
        play_paced(audio, Duration::from_millis(1500));
    };
    // OSC1 tab, then the Pitch tab on the OSC1 page (LCD pixels).
    tap_pixel(&engine, &mut audio, 50, 226);
    tap_pixel(&engine, &mut audio, 20, 55);
    let pitch_value = (56, 62, 84, 74);
    let before = engine.framebuffer().expect("framebuffer");

    // Knob 1 to its top end (value 127 shows +63 on the Pitch knob).
    assert!(engine.send_panel_input(PanelInput::Knob { knob: 0, value: 127 }));
    play_paced(&mut audio, Duration::from_secs(1));
    let turned = engine.framebuffer().expect("framebuffer");

    if let Some(dir) = std::env::var_os("VSYNTH_KNOB_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).expect("output dir");
        write_png(&dir.join("pitch_before.png"), &before);
        write_png(&dir.join("pitch_knob1_127.png"), &turned);
    }
    assert_ne!(region(&before, pitch_value), region(&turned, pitch_value), "knob 1 did not change the Pitch value");
}

/// Dragging a point of the ENVELOPE graph changes the envelope, as on the hardware (the sliders
/// only select on a touch). On the PATCH Edit TVA page the sustain point sits at (279, 157); a drag
/// down in 3 px steps every 30 ms, as the editor sends them, lowers the Sustain value under its slider.
#[test]
fn xt_envelope_drag_changes_the_sustain_value() {
    let Some((engine, mut audio)) = start_xt("envdrag") else {
        eprintln!("skipped: set VSYNTH_XT_ZIP to the V-Synth XT OS package to run this test");
        return;
    };
    let touch = |engine: &vxt_engine::EngineHandle, x: u16, y: u16, down: bool| {
        assert!(engine.send_panel_input(PanelInput::Touch { x, y, down }));
    };
    // TVA tab on the bottom row.
    touch(&engine, 225, 226, true);
    play_paced(&mut audio, Duration::from_millis(300));
    touch(&engine, 225, 226, false);
    play_paced(&mut audio, Duration::from_millis(1500));
    let sustain_value = (118, 188, 147, 198);
    let before = engine.framebuffer().expect("framebuffer");

    touch(&engine, 279, 157, true);
    play_paced(&mut audio, Duration::from_millis(60));
    for y in (160..=181).step_by(3) {
        touch(&engine, 279, y, true);
        play_paced(&mut audio, Duration::from_millis(30));
    }
    touch(&engine, 279, 181, false);
    play_paced(&mut audio, Duration::from_secs(1));
    let after = engine.framebuffer().expect("framebuffer");

    if let Some(dir) = std::env::var_os("VSYNTH_TOUCH_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).expect("output dir");
        write_png(&dir.join("env_before.png"), &before);
        write_png(&dir.join("env_dragged.png"), &after);
    }
    assert_ne!(region(&before, sustain_value), region(&after, sustain_value), "the envelope drag did not change Sustain");
}
