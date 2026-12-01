// SPDX-License-Identifier: GPL-3.0-only
#![allow(dead_code, reason = "each example includes this module and uses part of it")]
//! Shared scenario replay for the two differential binaries (`replay_rust`, `replay_native`).
//! The op grammar is the one of gearmulator's C++ reference harness (esp_ref.cpp); the two
//! binaries differ only in the chip they drive and in how they print its state.

use std::io::Write;

/// The board-facing surface the replay drives. Implemented by `esp_dsp::Esp<L>` (in
/// `replay_rust.rs`) and by `esp_native::NativeEsp` (in `replay_native.rs`).
pub trait Chip {
    fn reset(&mut self);
    fn host_write(&mut self, address: u32, value: u8);
    fn host_read(&self, address: u32) -> u8;
    fn write_pmem(&mut self, byte_address: u16, value: u8);
    fn write_pmem32(&mut self, word_index: u16, value: u32);
    fn write_gram(&mut self, value: i32, offset: u8);
    fn write_iram(&mut self, core: usize, value: i32, offset: u8);
    fn set_external_clock(&mut self, present: bool);
    fn set_dint_frame_cycles(&mut self, cycles: u32);
    fn set_eram_compression(&mut self, compress: bool);
    fn set_inhibit_fast_path(&mut self, enable: bool);
    fn set_receive_input(&mut self, input: Box<dyn FnMut(u8) -> i32 + Send>);
    fn clear_receive_input(&mut self);
    fn run_program(&mut self, clocks: u32);
    fn sync(&mut self);
    fn drain_dint_edges(&mut self);
    /// The state dump of the reference harness for the current frame.
    fn dump(&self, frame: u32, clocks: u32) -> String;
}

fn parse_num(s: &str) -> Result<i64, String> {
    let parsed = if let Some(hex) = s.strip_prefix("0x") { i64::from_str_radix(hex, 16) } else { s.parse::<i64>() };
    parsed.map_err(|e| format!("bad number {s:?}: {e}"))
}

/// splitmix64 over (seed, frame, operand); identical to the C++ reference.
pub fn lcg_input(seed: u64, frame: u64, operand: u8) -> i32 {
    let mut x = seed ^ frame.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(operand).wrapping_mul(0xD1B5_4A32_D192_ED03);
    x = x.wrapping_add(0x9E37_79B9_7E4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    x as u32 as i32
}

/// Replays `lines` on `chip`, writing the dump of every frame to `out`.
pub fn replay(chip: &mut dyn Chip, lines: &[&str], out: &mut dyn Write) -> Result<(), String> {
    let io_err = |e: std::io::Error| format!("output: {e}");
    let mut frames = 0u32;
    let mut recv: Option<u64> = None;
    let mut pending = 0u32;
    for raw in lines {
        let mut words = raw.split_whitespace();
        let Some(op) = words.next() else { continue };
        if op.starts_with('#') {
            continue;
        }
        let args: Vec<&str> = words.collect();
        let arg = |i: usize| -> Result<i64, String> {
            args.get(i).ok_or_else(|| format!("{op}: missing argument {i}")).and_then(|s| parse_num(s))
        };
        match op {
            "ERAM" => {}
            "W" => chip.host_write(arg(0)? as u32, arg(1)? as u8),
            "P8" => chip.write_pmem(arg(0)? as u16, arg(1)? as u8),
            "P32" => chip.write_pmem32(arg(0)? as u16, arg(1)? as u32),
            "G" => chip.write_gram(arg(1)? as i32, arg(0)? as u8),
            "IW" => chip.write_iram(arg(0)? as usize, arg(2)? as i32, arg(1)? as u8),
            "EXT" => chip.set_external_clock(arg(0)? != 0),
            "DFC" => chip.set_dint_frame_cycles(arg(0)? as u32),
            "COMP" => chip.set_eram_compression(arg(0)? != 0),
            "FAST" => chip.set_inhibit_fast_path(arg(0)? != 0),
            "RECV" => recv = Some(arg(0)? as u64),
            "NORECV" => {
                recv = None;
                chip.clear_receive_input();
            }
            "HREAD" => writeln!(out, "HREAD {} {}", arg(0)?, chip.host_read(arg(0)? as u32)).map_err(io_err)?,
            "RESET" => chip.reset(),
            "RUN" | "FRAME" => {
                let clocks = arg(0)? as u32;
                if let Some(seed) = recv {
                    let frame = u64::from(frames);
                    chip.set_receive_input(Box::new(move |operand| lcg_input(seed, frame, operand)));
                }
                chip.run_program(clocks);
                pending += clocks;
                if op == "FRAME" {
                    chip.sync();
                    out.write_all(chip.dump(frames, pending).as_bytes()).map_err(io_err)?;
                    chip.drain_dint_edges();
                    pending = 0;
                    frames += 1;
                }
            }
            "SYNC" => {
                chip.sync();
                out.write_all(chip.dump(frames, pending).as_bytes()).map_err(io_err)?;
                chip.drain_dint_edges();
                pending = 0;
                frames += 1;
            }
            other => return Err(format!("unknown op: {other}")),
        }
    }
    out.flush().map_err(io_err)
}

/// The ERAM size named by the scenario's `ERAM` line.
pub fn scenario_lg2(lines: &[&str]) -> Option<u32> {
    lines.iter().find_map(|l| l.trim().strip_prefix("ERAM ").map(|v| v.trim().parse::<u32>())).and_then(Result::ok)
}
