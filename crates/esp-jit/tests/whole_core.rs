// Whole-core comparison of the native engine against the interpreter, in the spirit of upstream's
// esp_whole_core_test.cpp (gearmulator, commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab,
// tests/esp_whole_core_test.cpp): random programs and random host traffic, both engines run the
// same operations, and the complete chip state must be identical after every frame (and, in the
// per-clock variant, after every DSP clock).
// SPDX-License-Identifier: GPL-3.0-only

use esp_dsp::Esp;
use esp_jit::Dispatcher;

/// xorshift64*: deterministic, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn word(&mut self, bits: u32) -> u32 {
        (self.next() as u32) & ((1u32 << bits) - 1)
    }
}

fn fnv(values: impl Iterator<Item = u64>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in values {
        h ^= v;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Everything the replay dump prints, as numbers, plus a hash of the delay memory.
fn fingerprint<const L: u32>(esp: &Esp<L>) -> Vec<i64> {
    let rt = esp.runtime();
    let mut out: Vec<i64> = Vec::new();
    out.extend(rt.core[0].iram.iter().map(|v| i64::from(*v)));
    out.extend(rt.core[1].iram.iter().map(|v| i64::from(*v)));
    out.extend(rt.gram.iter().map(|v| i64::from(*v)));
    out.extend([i64::from(rt.core[0].iram_pos), i64::from(rt.core[1].iram_pos)]);
    for k in &rt.core {
        out.extend([
            i64::from(k.pc),
            i64::from(k.pcjumpat),
            i64::from(k.pcjumpto),
            i64::from(k.last_mul_input_a),
            i64::from(k.last_coefficient_transform),
            i64::from(k.last_mul30),
            i64::from(k.skipfield_pos),
            i64::from(k.skipfield_neg),
            i64::from(k.predicate_ready),
            i64::from(k.predicate_values),
            i64::from(k.compare_pending),
            i64::from(k.compare_negative),
            i64::from(k.dint_pin),
            i64::from(k.irq1_sign),
        ]);
        for a in [&k.acc_a, &k.acc_b] {
            out.extend([i64::from(a.acc), i64::from(a.hist[0]), i64::from(a.hist[1]), i64::from(a.hist[2]), a.head as i64, i64::from(a.output_clear)]);
        }
    }
    out.extend(rt.mulcoeffs.iter().map(|v| i64::from(*v)));
    out.extend(rt.mailbox.iter().map(|v| i64::from(*v)));
    let q = &rt.eram;
    out.extend([
        i64::from(q.read_latch),
        i64::from(q.write_latch),
        i64::from(q.var_offset),
        i64::from(q.read_packed),
        i64::from(q.read_packed_next),
        i64::from(q.write_packed_next),
        i64::from(q.pos),
        q.cycle as i64,
        q.cycle_commit as i64,
        q.cycle_start_next as i64,
        q.cycle_start_current as i64,
        q.next_command_cycle as i64,
        i64::from(q.mode_current),
        i64::from(q.mode_next),
        i64::from(q.active_current),
        i64::from(q.active_next),
        i64::from(q.short_current),
        i64::from(q.short_next),
        i64::from(q.low_effective_addr),
        i64::from(q.read_raw_next),
        i64::from(q.deferred_command),
        i64::from(q.effective_addr),
        i64::from(q.imm_offset_acc_next),
        i64::from(q.high_offset),
        i64::from(q.var_offset_next),
        i64::from(q.write_latch_next),
        fnv(q.memory.iter().map(|v| u64::from(*v as u32))) as i64,
        fnv(q.packed.iter().map(|v| u64::from(*v))) as i64,
        i64::from(esp.read_dint()),
        i64::from(esp.read_host_reg()),
    ]);
    out.extend(esp.dint_edges().iter().map(|e| (i64::from(e.cycle) << 16) | (i64::from(e.before) << 8) | i64::from(e.after)));
    out
}

/// Host operations applied to both engines, identically.
#[derive(Clone, Copy, Debug)]
enum Op {
    Config(u16, u8),
    Program(u16, u32),
    Gram(u8, i32),
    Frame(u32),
}

/// A random host script: a configuration that mostly keeps the output enabled, a program with
/// random words everywhere (branches, ERAM fields, GRAM stalls, host tails) and frame traffic
/// interleaved with program and configuration edits.
fn script(rng: &mut Rng, frames: usize) -> Vec<Op> {
    let mut ops = vec![Op::Config(0x2000, 0xaa), Op::Config(0x2002, 0x90), Op::Config(0x2004, 0xc7)];
    // 2003: ERAM codec and conditional branches; 2005: bus and output clears (usually clear).
    let c3 = match rng.below(4) {
        0 => 0x44u8,
        1 => 0x54,
        2 => 0x14,
        _ => 0x40,
    } | if rng.below(2) == 0 { 0x10 } else { 0 };
    ops.push(Op::Config(0x2003, c3));
    let c5 = if rng.below(6) == 0 { 0x60u8 } else { 0x10 * rng.below(2) as u8 };
    ops.push(Op::Config(0x2005, c5));
    for pc in 0..1536u16 {
        // Dense random program, with a fraction of NOPs so both paths are exercised.
        let word = if rng.below(5) == 0 { 0 } else { rng.word(if pc < 1024 { 24 } else { 28 }) };
        ops.push(Op::Program(pc, word));
    }
    for _ in 0..frames {
        match rng.below(12) {
            0 => ops.push(Op::Program(rng.below(1536) as u16, rng.word(24))),
            1 => ops.push(Op::Config(0x2005, if rng.below(2) == 0 { 0x60 } else { 0x10 })),
            2 => ops.push(Op::Config(0x2003, (rng.next() as u8) & 0x76)),
            _ => {}
        }
        for g in 0..16u8 {
            ops.push(Op::Gram(g, (rng.next() as i32) >> 8));
        }
        ops.push(Op::Frame(768));
    }
    ops
}

fn apply<const L: u32>(esp: &mut Dispatcher<L>, op: Op) {
    match op {
        Op::Config(addr, value) => esp.host_write(u32::from(addr), value),
        Op::Program(pc, word) => esp.write_pmem32(pc, word),
        Op::Gram(slot, value) => esp.write_gram(value, slot),
        Op::Frame(clocks) => {
            esp.run_program(clocks);
            esp.sync();
            esp.drain_dint_edges().for_each(drop);
        }
    }
}

/// Runs one script on both engines, comparing after every frame. Returns the first mismatch.
fn frame_compare<const L: u32>(ops: &[Op]) -> Result<u64, String> {
    let mut native: Dispatcher<L> = Dispatcher::new();
    let mut interp: Dispatcher<L> = Dispatcher::new();
    interp.set_native(false);
    native.set_external_clock(true);
    interp.set_external_clock(true);
    let mut frames = 0u64;
    for (i, op) in ops.iter().enumerate() {
        apply(&mut native, *op);
        apply(&mut interp, *op);
        if let Op::Frame(_) = op {
            frames += 1;
            if fingerprint(&native) != fingerprint(&interp) {
                return Err(format!("frame {frames} (op {i}) differs"));
            }
        }
    }
    Ok(native.stats().kernel_frames)
}

/// The same comparison after every DSP clock, so a mismatch names its cycle.
fn clock_compare<const L: u32>(ops: &[Op]) -> Result<(), String> {
    let mut native: Dispatcher<L> = Dispatcher::new();
    let mut interp: Dispatcher<L> = Dispatcher::new();
    interp.set_native(false);
    native.set_external_clock(true);
    interp.set_external_clock(true);
    for op in ops {
        match *op {
            Op::Frame(clocks) => {
                for k in 0..clocks {
                    native.run_program(1);
                    interp.run_program(1);
                    if fingerprint(&native) != fingerprint(&interp) {
                        return Err(format!("clock {k} of a frame differs"));
                    }
                }
                native.sync();
                interp.sync();
                native.drain_dint_edges().for_each(drop);
                interp.drain_dint_edges().for_each(drop);
            }
            other => {
                apply(&mut native, other);
                apply(&mut interp, other);
            }
        }
    }
    Ok(())
}

#[test]
fn random_programs_match_interpreter_frame_by_frame() {
    let mut failures = Vec::new();
    let mut kernel_frames = 0u64;
    for seed in 1..=24u64 {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ seed.wrapping_mul(0x1234_5677));
        let ops = script(&mut rng, 12);
        match frame_compare::<19>(&ops) {
            Ok(k) => kernel_frames += k,
            Err(e) => failures.push(format!("seed {seed}: {e}")),
        }
        match frame_compare::<0>(&ops) {
            Ok(k) => kernel_frames += k,
            Err(e) => failures.push(format!("seed {seed} (no ERAM): {e}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(kernel_frames > 0, "no frame ran in the kernel");
}

#[test]
fn random_programs_match_interpreter_clock_by_clock() {
    for seed in 100..=101u64 {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ seed);
        let ops = script(&mut rng, 2);
        clock_compare::<19>(&ops).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    }
}
