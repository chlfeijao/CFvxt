//! Start the engine on a package and play it in real time, for measurements.
//!
//! ```text
//! cargo run --release -p vxt-engine --example bench -- <package.zip> <cache-dir> <seconds> [single|chord|none]
//! ```
//!
//! The consumer pulls frames at the 44.1 kHz clock, like a sound card. Wrap the run in
//! `/usr/bin/time -p` for the process CPU time (the engine thread is the only busy thread). The
//! environment variable `BENCH_FILL` overrides the fill target in frames.
#![allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "bench arithmetic")]

use std::time::{Duration, Instant};

use vxt_engine::{Config, Engine, Status};

/// Frames per second the engine delivers.
const RATE: f64 = 44_100.0;

#[allow(clippy::too_many_lines, reason = "a measurement script reads top to bottom")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(package), Some(cache), Some(secs)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("usage: bench <package.zip> <cache-dir> <seconds> [single|chord|none]");
        std::process::exit(2);
    };
    let secs: f64 = secs.parse().expect("seconds");
    let mode = args.get(3).map_or("single", String::as_str);
    let notes: &[u8] = match mode {
        "none" => &[],
        "chord" => &[0x3c, 0x40, 0x43],
        _ => &[0x3c],
    };

    let mut config = Config::new(package, cache);
    if let Some(fill) = std::env::var("BENCH_FILL").ok().and_then(|v| v.parse().ok()) {
        config.options.target_fill_frames = fill;
    }
    let t0 = Instant::now();
    let mut engine = Engine::start(config).expect("spawn engine");
    match engine.wait_ready(Duration::from_hours(1)) {
        Status::Ready { from_cache, elapsed } => {
            eprintln!(
                "ready in {:.2} s (from_cache={from_cache}, engine elapsed {:.2} s)",
                t0.elapsed().as_secs_f64(),
                elapsed.as_secs_f64()
            );
        }
        other => {
            eprintln!("engine did not become ready: {other:?}");
            std::process::exit(1);
        }
    }

    let mut audio = engine.take_audio().expect("audio port");
    // "early" sends the notes before the audio gate opens, to show what a host sending at start gets.
    let early = args.get(4).is_some_and(|s| s == "early");
    if early {
        for &n in notes {
            audio.send_midi(audio.consumed(), &[0x90, n, 0x64]);
        }
    }
    while !audio.is_ready() {
        std::thread::sleep(Duration::from_millis(10));
    }
    if !early {
        for &n in notes {
            audio.send_midi(audio.consumed(), &[0x90, n, 0x64]);
        }
    }

    let mut block = vec![[0.0f32; 2]; 512];
    let mut pulled = 0u64;
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    let mut sec_sum_sq = 0.0f64;
    let mut sec_frames = 0u64;
    let mut next_report = 1.0;
    let mut sent_off = false;
    let run = Instant::now();
    loop {
        let elapsed = run.elapsed().as_secs_f64();
        if elapsed >= secs {
            break;
        }
        if !sent_off && elapsed >= secs * 0.75 && !notes.is_empty() {
            for &n in notes {
                audio.send_midi(audio.consumed(), &[0x80, n, 0x40]);
            }
            sent_off = true;
        }
        let due = ((elapsed * RATE) as u64).saturating_sub(pulled).min(block.len() as u64) as usize;
        let n = audio.pop_frames(&mut block[..due]);
        for f in &block[..n] {
            for &s in f {
                peak = peak.max(s.abs());
                sum_sq += f64::from(s) * f64::from(s);
                sec_sum_sq += f64::from(s) * f64::from(s);
            }
        }
        sec_frames += n as u64;
        pulled += due as u64;
        if elapsed >= next_report {
            let stats = engine.stats();
            let rms = (sec_sum_sq / (2.0 * sec_frames.max(1) as f64)).sqrt();
            eprintln!(
                "t={elapsed:4.1}s rms {rms:.4} frames {sec_frames:6} underrun_frames {:6} produced {:8} cycles {:.1}M",
                stats.underrun_frames,
                stats.produced_frames,
                stats.cycles as f64 / 1e6
            );
            next_report += 1.0;
            sec_sum_sq = 0.0;
            sec_frames = 0;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let stats = engine.stats();
    let total_frames = (stats.produced_frames).max(1) as f64;
    let rms = (sum_sq / (2.0 * total_frames)).sqrt();
    let emulated = stats.cycles as f64 / 240e6;
    eprintln!(
        "mode {mode}: played {:.2} s, peak {peak:.4}, rms {rms:.4}; underrun calls {} (frames {}), produced {} frames",
        run.elapsed().as_secs_f64(),
        stats.underrun_calls,
        stats.underrun_frames,
        stats.produced_frames
    );
    eprintln!(
        "machine: {} cycles, {} skipped by idle-loop skipping, {emulated:.2} s of emulated time since power-on",
        stats.cycles, stats.skipped_cycles
    );
}
