// SPDX-License-Identifier: GPL-3.0-only
//! Reference side of the differential check: replays a scenario on the Rust interpreter
//! (`esp_dsp::Esp`) and prints the full state dump of every frame.
//!
//! ```text
//! cargo run --release -p esp-native --example replay_rust -- <scenario>
//! ```

#[path = "common/mod.rs"]
mod common;

use std::fmt::Write as _;
use std::io::{self, BufWriter};
use std::process::ExitCode;

use common::Chip;
use esp_dsp::{EramRuntime, Esp};

fn fnv32(values: impl Iterator<Item = u32>) -> u64 {
    let mut h: u64 = 1_469_598_103_934_665_603;
    for v in values {
        h ^= u64::from(v);
        h = h.wrapping_mul(1_099_511_628_211);
    }
    h
}

// Field for field the dump of esp_ref.cpp and of shim/esp_native.cpp.
#[allow(clippy::too_many_lines, reason = "one statement per dump line, in the reference harness's order")]
fn dump_text<const L: u32>(esp: &Esp<L>, frame: u32, clocks: u32) -> String {
    let rt = esp.runtime();
    let mut out = String::new();
    let _ = writeln!(out, "F {frame} clocks={clocks}");
    out.push_str("IRAM0");
    for v in rt.core[0].iram {
        let _ = write!(out, " {v}");
    }
    out.push_str("\nIRAM1");
    for v in rt.core[1].iram {
        let _ = write!(out, " {v}");
    }
    out.push_str("\nGRAM");
    for v in rt.gram {
        let _ = write!(out, " {v}");
    }
    let _ = writeln!(out, "\nPOS {} {}", rt.core[0].iram_pos, rt.core[1].iram_pos);
    for (c, k) in rt.core.iter().enumerate() {
        let _ = writeln!(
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
        );
        for (name, a) in [("A", &k.acc_a), ("B", &k.acc_b)] {
            let _ = writeln!(
                out,
                "ACC {c} {name} acc={} hist={},{},{} head={} oc={}",
                a.acc,
                a.hist[0],
                a.hist[1],
                a.hist[2],
                a.head,
                u8::from(a.output_clear)
            );
        }
    }
    out.push_str("MUL");
    for v in rt.mulcoeffs {
        let _ = write!(out, " {v}");
    }
    let _ = writeln!(out, "\nMBOX {} {} {} {}", rt.mailbox[0], rt.mailbox[1], rt.mailbox[2], rt.mailbox[3]);
    let q: &EramRuntime<L> = &rt.eram;
    let _ = writeln!(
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
    );
    let _ = writeln!(
        out,
        "ERAMHASH {} {}",
        fnv32(q.memory.iter().map(|v| *v as u32)),
        fnv32(q.packed.iter().map(|v| u32::from(*v)))
    );
    let _ = write!(out, "HOST {}", esp.read_host_reg());
    for a in 0..4 {
        let _ = write!(out, " {}", esp.host_read(a));
    }
    out.push_str("\nCFG");
    for i in 0..8 {
        let _ = write!(out, " {}", esp.config(i));
    }
    let _ = write!(out, "\nDINT {} inh={}", esp.read_dint(), esp.inhibited_frames());
    for e in esp.dint_edges() {
        let _ = write!(out, " ({},{},{})", e.cycle, e.before, e.after);
    }
    out.push('\n');
    out
}

impl<const L: u32> Chip for Esp<L> {
    fn reset(&mut self) {
        Esp::reset(self);
    }
    fn host_write(&mut self, address: u32, value: u8) {
        Esp::host_write(self, address, value);
    }
    fn host_read(&self, address: u32) -> u8 {
        Esp::host_read(self, address)
    }
    fn write_pmem(&mut self, byte_address: u16, value: u8) {
        Esp::write_pmem(self, byte_address, value);
    }
    fn write_pmem32(&mut self, word_index: u16, value: u32) {
        Esp::write_pmem32(self, word_index, value);
    }
    fn write_gram(&mut self, value: i32, offset: u8) {
        Esp::write_gram(self, value, offset);
    }
    fn write_iram(&mut self, core: usize, value: i32, offset: u8) {
        Esp::write_iram(self, core, value, offset);
    }
    fn set_external_clock(&mut self, present: bool) {
        Esp::set_external_clock(self, present);
    }
    fn set_dint_frame_cycles(&mut self, cycles: u32) {
        Esp::set_dint_frame_cycles(self, cycles);
    }
    fn set_eram_compression(&mut self, compress: bool) {
        Esp::set_eram_compression(self, compress);
    }
    fn set_inhibit_fast_path(&mut self, enable: bool) {
        Esp::set_inhibit_fast_path(self, enable);
    }
    fn set_receive_input(&mut self, input: Box<dyn FnMut(u8) -> i32 + Send>) {
        Esp::set_receive_input(self, input);
    }
    fn clear_receive_input(&mut self) {
        Esp::clear_receive_input(self);
    }
    fn run_program(&mut self, clocks: u32) {
        Esp::run_program(self, clocks);
    }
    fn sync(&mut self) {
        Esp::sync(self);
    }
    fn drain_dint_edges(&mut self) {
        Esp::drain_dint_edges(self).for_each(drop);
    }
    fn dump(&self, frame: u32, clocks: u32) -> String {
        dump_text(self, frame, clocks)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: replay_rust <scenario>");
        return ExitCode::from(2);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut chip: Box<dyn Chip> = match common::scenario_lg2(&lines) {
        Some(0) => Box::new(Esp::<0>::new()),
        Some(17) => Box::new(Esp::<17>::new()),
        Some(18) => Box::new(Esp::<18>::new()),
        Some(19) => Box::new(Esp::<19>::new()),
        _ => {
            eprintln!("scenario must start with ERAM 0|17|18|19");
            return ExitCode::from(2);
        }
    };
    let mut out = BufWriter::new(io::stdout().lock());
    match common::replay(chip.as_mut(), &lines, &mut out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
