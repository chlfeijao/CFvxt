// Rust side of the differential test for gearmulator source/ronaldo/custom_chips/esp/esp_interpreter.h:
// replays a scenario on the esp-jit native engine (or, with --interp, on the interpreter alone) and
// prints the state dump that the C++ reference prints. Same grammar and dump format as esp-dsp's
// `replay` example, which this is a copy of with the engine switch.
// Upstream: https://github.com/dsp56300/gearmulator (commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab)
// SPDX-License-Identifier: GPL-3.0-only
//! Replays an ESP scenario on the Rust interpreter and prints the state dump that the C++
//! reference (`esp_ref`, built from the upstream headers) prints for the same file. The two
//! outputs are compared byte for byte by the differential driver.
//!
//! ```text
//! cargo run --release -p esp-jit --example replay -- <scenario> [--bench] [--interp]
//! ```
//!
//! The scenario grammar is documented at the top of the C++ reference harness.

use std::fs;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::time::Instant;

use esp_dsp::{EramRuntime, Esp};
use esp_jit::Dispatcher;

fn parse_num(s: &str) -> Result<i64, String> {
    let parsed = if let Some(hex) = s.strip_prefix("0x") {
        i64::from_str_radix(hex, 16)
    } else {
        s.parse::<i64>()
    };
    parsed.map_err(|e| format!("bad number {s:?}: {e}"))
}

/// splitmix64 over (seed, frame, operand); identical to the C++ reference.
fn lcg_input(seed: u64, frame: u64, operand: u8) -> i32 {
    let mut x = seed ^ frame.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(operand).wrapping_mul(0xD1B5_4A32_D192_ED03);
    x = x.wrapping_add(0x9E37_79B9_7E4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    x as u32 as i32
}

fn fnv32(values: impl Iterator<Item = u32>) -> u64 {
    let mut h: u64 = 1_469_598_103_934_665_603;
    for v in values {
        h ^= u64::from(v);
        h = h.wrapping_mul(1_099_511_628_211);
    }
    h
}

#[allow(clippy::too_many_lines, reason = "one statement per dump line, in the reference harness's order")]
fn dump<const L: u32, W: Write>(esp: &Esp<L>, frame: u32, clocks: u32, out: &mut W) -> io::Result<()> {
    let rt = esp.runtime();
    writeln!(out, "F {frame} clocks={clocks}")?;
    write!(out, "IRAM0")?;
    for v in rt.core[0].iram {
        write!(out, " {v}")?;
    }
    write!(out, "\nIRAM1")?;
    for v in rt.core[1].iram {
        write!(out, " {v}")?;
    }
    write!(out, "\nGRAM")?;
    for v in rt.gram {
        write!(out, " {v}")?;
    }
    writeln!(out, "\nPOS {} {}", rt.core[0].iram_pos, rt.core[1].iram_pos)?;
    for (c, k) in rt.core.iter().enumerate() {
        writeln!(
            out,
            "CORE {c} pc={} jat={} jto={} lmi={} lct={} lm30={} skP={} skN={} prR={} prV={} cmpP={} cmpN={} dint={} irq1={}",
            k.pc,
            k.pcjumpat,
            k.pcjumpto,
            k.last_mul_input_a,
            k.last_coefficient_transform,
            u8::from(k.last_mul30),
            k.skipfield_pos,
            k.skipfield_neg,
            k.predicate_ready,
            k.predicate_values,
            u8::from(k.compare_pending),
            u8::from(k.compare_negative),
            k.dint_pin,
            u8::from(k.irq1_sign),
        )?;
        for (name, a) in [("A", &k.acc_a), ("B", &k.acc_b)] {
            writeln!(
                out,
                "ACC {c} {name} acc={} hist={},{},{} head={} oc={}",
                a.acc, a.hist[0], a.hist[1], a.hist[2], a.head, u8::from(a.output_clear)
            )?;
        }
    }
    write!(out, "MUL")?;
    for v in rt.mulcoeffs {
        write!(out, " {v}")?;
    }
    writeln!(out, "\nMBOX {} {} {} {}", rt.mailbox[0], rt.mailbox[1], rt.mailbox[2], rt.mailbox[3])?;
    let q: &EramRuntime<L> = &rt.eram;
    writeln!(
        out,
        "ERAM mm={} cmp={} sb={} pos={} cyc={} cyccommit={} csn={} csc={} ncc={} mc={} mn={} ac={} an={} sc={} sn={} lea={} rrn={} rl={} wl={} wln={} vo={} rp={} rpn={} wpn={} ea={} ioan={} ho={} von={} dc={} act={}",
        q.memory_mode,
        u8::from(q.compress),
        u8::from(q.static_bus),
        q.pos,
        q.cycle,
        q.cycle_commit,
        q.cycle_start_next,
        q.cycle_start_current,
        q.next_command_cycle,
        q.mode_current,
        q.mode_next,
        u8::from(q.active_current),
        u8::from(q.active_next),
        u8::from(q.short_current),
        u8::from(q.short_next),
        q.low_effective_addr,
        q.read_raw_next,
        q.read_latch,
        q.write_latch,
        q.write_latch_next,
        q.var_offset,
        q.read_packed,
        q.read_packed_next,
        q.write_packed_next,
        q.effective_addr,
        q.imm_offset_acc_next,
        q.high_offset,
        q.var_offset_next,
        q.deferred_command,
        u8::from(q.active()),
    )?;
    writeln!(
        out,
        "ERAMHASH {} {}",
        fnv32(q.memory.iter().map(|v| *v as u32)),
        fnv32(q.packed.iter().map(|v| u32::from(*v)))
    )?;
    write!(out, "HOST {}", esp.read_host_reg())?;
    for a in 0..4 {
        write!(out, " {}", esp.host_read(a))?;
    }
    write!(out, "\nCFG")?;
    for i in 0..8 {
        write!(out, " {}", esp.config(i))?;
    }
    write!(out, "\nDINT {} inh={}", esp.read_dint(), esp.inhibited_frames())?;
    for e in esp.dint_edges() {
        write!(out, " ({},{},{})", e.cycle, e.before, e.after)?;
    }
    writeln!(out)
}

fn sync_and_dump<const L: u32, W: Write>(
    esp: &mut Dispatcher<L>,
    frame: u32,
    clocks: u32,
    bench: bool,
    out: &mut W,
    seconds: &mut f64,
) -> Result<(), String> {
    let t0 = Instant::now();
    esp.sync();
    *seconds += t0.elapsed().as_secs_f64();
    if !bench {
        dump(&**esp, frame, clocks, out).map_err(|e| format!("output: {e}"))?;
    }
    esp.drain_dint_edges().for_each(drop);
    Ok(())
}

#[allow(clippy::cast_precision_loss, reason = "the rate is only printed")]
fn run<const L: u32, W: Write>(lines: &[&str], bench: bool, native: bool, out: &mut W) -> Result<(), String> {
    let mut esp: Dispatcher<L> = Dispatcher::new();
    esp.set_native(native);
    let mut frames = 0u32;
    let mut recv: Option<u64> = None;
    let mut seconds = 0f64;
    let mut clocks_run = 0u64;
    let mut pending = 0u32;
    let io_err = |e: io::Error| format!("output: {e}");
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
            "W" => esp.host_write(arg(0)? as u32, arg(1)? as u8),
            "P8" => esp.write_pmem(arg(0)? as u16, arg(1)? as u8),
            "P32" => esp.write_pmem32(arg(0)? as u16, arg(1)? as u32),
            "G" => esp.write_gram(arg(1)? as i32, arg(0)? as u8),
            "IW" => esp.write_iram(arg(0)? as usize, arg(2)? as i32, arg(1)? as u8),
            "EXT" => esp.set_external_clock(arg(0)? != 0),
            "DFC" => esp.set_dint_frame_cycles(arg(0)? as u32),
            "COMP" => esp.set_eram_compression(arg(0)? != 0),
            "FAST" => esp.set_inhibit_fast_path(arg(0)? != 0),
            "RECV" => recv = Some(arg(0)? as u64),
            "NORECV" => {
                recv = None;
                esp.clear_receive_input();
            }
            "HREAD" => {
                if !bench {
                    writeln!(out, "HREAD {} {}", arg(0)?, esp.host_read(arg(0)? as u32)).map_err(io_err)?;
                }
            }
            "RESET" => esp.reset(),
            "RUN" | "FRAME" => {
                let clocks = arg(0)? as u32;
                if let Some(seed) = recv {
                    let frame = u64::from(frames);
                    esp.set_receive_input(move |operand| lcg_input(seed, frame, operand));
                }
                let t0 = Instant::now();
                esp.run_program(clocks);
                seconds += t0.elapsed().as_secs_f64();
                clocks_run += u64::from(clocks);
                pending += clocks;
                if op == "FRAME" {
                    sync_and_dump(&mut esp, frames, pending, bench, out, &mut seconds)?;
                    pending = 0;
                    frames += 1;
                }
            }
            "SYNC" => {
                sync_and_dump(&mut esp, frames, pending, bench, out, &mut seconds)?;
                pending = 0;
                frames += 1;
            }
            other => return Err(format!("unknown op: {other}")),
        }
    }
    if bench {
        let rate = if seconds > 0.0 { clocks_run as f64 / seconds } else { 0.0 };
        let st = esp.stats();
        eprintln!(
            "rust frames={frames} clocks={clocks_run} seconds={seconds:.6} clocks_per_second={rate:.0} inhibited={} kernel_frames={} interpreted_frames={} compiles={} compile_seconds={:.6} bodies={} code_bytes={}",
            esp.inhibited_frames(),
            st.kernel_frames,
            st.interpreted_frames,
            st.compiles,
            st.compile_time.as_secs_f64(),
            st.last_bodies,
            st.last_code_bytes
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: replay <scenario> [--bench] [--interp]");
        return ExitCode::from(2);
    };
    let bench = args.iter().any(|a| a == "--bench");
    let native = !args.iter().any(|a| a == "--interp");
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let lg2 = lines
        .iter()
        .find_map(|l| l.trim().strip_prefix("ERAM ").map(|v| v.trim().parse::<u32>()))
        .and_then(Result::ok);
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let result = match lg2 {
        Some(0) => run::<0, _>(&lines, bench, native, &mut out),
        Some(17) => run::<17, _>(&lines, bench, native, &mut out),
        Some(18) => run::<18, _>(&lines, bench, native, &mut out),
        Some(19) => run::<19, _>(&lines, bench, native, &mut out),
        _ => Err("scenario must start with ERAM 0|17|18|19".to_string()),
    };
    if let Err(e) = out.flush() {
        eprintln!("{e}");
        return ExitCode::from(2);
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
