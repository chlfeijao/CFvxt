// SPDX-License-Identifier: GPL-3.0-only
//! Throughput of the native wrapper on a real scenario. The setup ops run once, then each frame
//! applies that frame's G writes and runs `run_frame(768)` (runProgram + sync). The scenario's
//! frames are cycled to the requested count, the same way for every engine.
//!
//! ```text
//! cargo run --release -p esp-native --example bench_native -- <scenario> <interp|native> <frames> [dump-file]
//! ```
//!
//! With a dump file, every frame's full state dump is written (used to check that the native
//! and interpreter engines agree over the whole run).

#[path = "common/mod.rs"]
mod common;

use std::io::Write;
use std::time::Instant;

use esp_native::{Compile, Engine, FRAME_CLOCKS, NativeEsp};

enum Setup {
    Host(u32, u8),
    Pmem(u16, u8),
    Pmem32(u16, u32),
    External(bool),
    Compression(bool),
}

fn parse(text: &str) -> (u32, Vec<Setup>, Vec<Vec<(u8, i32)>>) {
    let mut lg2 = 0;
    let mut setup = Vec::new();
    let mut frames: Vec<Vec<(u8, i32)>> = Vec::new();
    let mut pending: Vec<(u8, i32)> = Vec::new();
    let mut started = false;
    let num = |s: &str| -> i64 {
        if let Some(h) = s.strip_prefix("0x") { i64::from_str_radix(h, 16).unwrap() } else { s.parse().unwrap() }
    };
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let Some(op) = w.next() else { continue };
        let a: Vec<&str> = w.collect();
        match op {
            "ERAM" => lg2 = num(a[0]) as u32,
            "W" => {
                assert!(!started, "host writes are setup only in this benchmark");
                setup.push(Setup::Host(num(a[0]) as u32, num(a[1]) as u8));
            }
            "P8" => setup.push(Setup::Pmem(num(a[0]) as u16, num(a[1]) as u8)),
            "P32" => setup.push(Setup::Pmem32(num(a[0]) as u16, num(a[1]) as u32)),
            "EXT" => setup.push(Setup::External(num(a[0]) != 0)),
            "COMP" => setup.push(Setup::Compression(num(a[0]) != 0)),
            "G" => pending.push((num(a[0]) as u8, num(a[1]) as i32)),
            "FRAME" => {
                started = true;
                frames.push(std::mem::take(&mut pending));
            }
            _ => {}
        }
    }
    (lg2, setup, frames)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: bench_native <scenario> <interp|native> <frames> [dump-file]");
        std::process::exit(2);
    }
    let text = std::fs::read_to_string(&args[1]).expect("read scenario");
    let engine = if args[2] == "native" { Engine::Native } else { Engine::Interpreter };
    let frames: u32 = args[3].parse().expect("frame count");
    let mut dump = args.get(4).map(|p| std::fs::File::create(p).expect("create dump file"));

    let (lg2, setup, batches) = parse(&text);
    let mut esp = NativeEsp::new(lg2, engine, Compile::Synchronous).expect("supported ERAM size");
    for s in &setup {
        match *s {
            Setup::Host(a, v) => esp.host_write(a, v),
            Setup::Pmem(a, v) => esp.write_pmem(a, v),
            Setup::Pmem32(i, v) => esp.write_pmem32(i, v),
            Setup::External(p) => esp.set_external_clock(p),
            Setup::Compression(c) => esp.set_eram_compression(c),
        }
    }

    let mut seconds = 0f64;
    let mut first_native = None;
    let mut last_native = 0u64;
    for f in 0..frames {
        for &(offset, value) in &batches[f as usize % batches.len()] {
            esp.write_gram(value, offset);
        }
        let t0 = Instant::now();
        esp.run_frame(FRAME_CLOCKS);
        let dt = t0.elapsed().as_secs_f64();
        seconds += dt;
        let native_now = esp.statistics().native;
        if native_now > last_native && first_native.is_none() {
            first_native = Some(dt);
        }
        last_native = native_now;
        if let Some(out) = dump.as_mut() {
            out.write_all(esp.dump_state(f, FRAME_CLOCKS).as_bytes()).expect("write dump");
        }
        esp.drain_dint_edges();
    }
    let s = esp.statistics();
    let clocks = f64::from(frames) * f64::from(FRAME_CLOCKS);
    println!(
        "engine={} lg2={} frames={} seconds={:.4} Mclk_per_s={:.2} interpreted={} native={} compiles={} adopted={} failed={} first_native_frame_s={:.4}",
        args[2],
        lg2,
        frames,
        seconds,
        clocks / seconds / 1e6,
        s.interpreted,
        s.native,
        s.compiles,
        s.adopted,
        s.failed,
        first_native.unwrap_or(0.0),
    );
}
