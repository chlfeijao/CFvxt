// Rust port of gearmulator tests/esp_test_main.cpp, unitTests() (interpreter-path checks).
// Upstream: https://github.com/dsp56300/gearmulator (commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab)
// SPDX-License-Identifier: GPL-3.0-only
//! Ported from gearmulator `tests/esp_test_main.cpp`, `unitTests()`: the interpreter-path
//! checks that need no hardware fixtures. Upstream's `Dispatcher<17>` interpreter engine maps to
//! `Esp<17>` here (the dispatcher's native-kernel branches are out of scope).
//!
//! Skipped (not ported): the `runSequential` scheduling checks, the native-branch
//! checks (JIT engine), the schedule-hash probe (an upstream cache, not part of the chip), and the
//! hardware corpus, host, IRQ and sequence fixtures (fixture headers not downloaded).

use esp_dsp::Esp17;

const SET_DINT: u32 = (0x34 << 16) | (0xc4 << 10);
const CORE1: u16 = 0x400;

/// upstream `word(op, m, s, c, field)`.
fn word(op: u32, m: u32, s: u32, c: u32, field: u32) -> u32 {
    (op << 16) | (m << 10) | (s << 8) | (c & 0xff) | (field << 23)
}

#[test]
fn eram_compression_is_configurable() {
    let mut e = Esp17::new();
    assert!(e.is_eram_compression(), "ERAM compression models the JP-8000 board by default");
    e.set_eram_compression(false);
    assert!(!e.is_eram_compression(), "ERAM compression is configurable per board");
    e.set_eram_compression(true);
    assert!(e.is_eram_compression());
}

#[test]
fn core1_c4_leaves_irq1_idle_high() {
    let mut e = Esp17::new();
    e.set_eram_compression(true);
    // A negative core1 IRAM operand on C4 cannot drive the separate IRQ1 pin.
    e.write_pmem32(CORE1, SET_DINT);
    e.write_iram(1, -1, 0xc4);
    e.run_program(768);
    e.sync();
    assert_eq!(e.read_dint(), 2, "core1 C4 leaves IRQ1 idle high");
}

#[test]
fn irq0_retains_level_until_synchronization() {
    let mut e = Esp17::new();
    e.write_pmem32(0, word(0x04, 3, 0, 0xd5, 0));
    e.write_pmem32(4, SET_DINT);
    e.run_program(768);
    assert_eq!(e.read_dint() & 1, 0, "IRQ0 retains its published level until synchronization");
    e.sync();
    assert_eq!(e.read_dint() & 1, 1, "negative selected accumulator publishes IRQ0 high");
    e.write_pmem32(0, word(0x04, 3, 0, 43, 0));
    e.run_program(768);
    e.sync();
    assert_eq!(e.read_dint() & 1, 0, "positive selected accumulator publishes IRQ0 low");
}

/// CMP at PC 0 establishes the condition; a MAC result is observed three instructions later
/// through a store from the accumulator pipe.
fn cmp_window(compare_coefficient: u32, mac_pc: u16) -> i32 {
    let mut e = Esp17::new();
    e.write_pmem32(0, word(0x50, 1, 0, compare_coefficient, 0));
    e.write_pmem32(mac_pc, word(0x04, 1, 0, 0x7f, 0));
    e.write_pmem32(mac_pc + 3, word(0x08, 0x20, 0, 0, 0));
    e.run_program(768);
    e.read_iram(0, 0x20)
}

#[test]
fn cmp_suppresses_the_mac_inside_the_skip_windows() {
    assert_eq!(cmp_window(0xff, 7), 0, "CMP zeroes the MAC input in the negative skip window");
    assert_eq!(cmp_window(0x01, 5), 0, "CMP zeroes the MAC input in the positive skip window");
    assert!(cmp_window(0xff, 5) > 0, "CMP preserves the MAC input outside the negative skip window");
}

/// Branches: A supplies the condition, B the independent IRQ marker; DINT reads the selected
/// delayed accumulator, not IRAM.
fn conditional_jump(coefficient: u32, jump_type: u32) -> u8 {
    let mut e = Esp17::new();
    e.write_pmem32(0, word(0x14, 3, 0, 0xff, 0)); // B negative
    e.write_pmem32(1, word(4, 1, 0, coefficient, 0));
    e.write_pmem32(4, word(0x34, 0xc0 | jump_type, 0, 12, 0));
    e.write_pmem32(5, word(0x34, 0xe4, 0, 0, 0)); // first delay slot: IRQ0 high
    e.write_pmem32(6, word(0x14, 3, 0, 0x7f, 0)); // second delay slot: B positive
    e.write_pmem32(9, word(0x34, 0xe4, 0, 0, 0)); // fallthrough: IRQ0 low
    e.run_program(768);
    e.sync();
    e.read_dint() & 1
}

#[test]
fn conditional_jumps_follow_their_condition() {
    assert_eq!(conditional_jump(0, 0), 1, "zero jump takes the branch after both delay slots");
    assert_eq!(conditional_jump(0xff, 1), 1, "negative jump takes the branch");
    assert_eq!(conditional_jump(0x7f, 2), 1, "positive jump takes the branch");
    assert_eq!(conditional_jump(0x7f, 1), 0, "untaken jump executes the fallthrough IRQ instruction");
    assert_eq!(conditional_jump(0, 3), 1, "unconditional jump skips the fallthrough IRQ instruction");
}

#[test]
fn backward_branch_preserves_the_irq_latch_within_the_clock_budget() {
    let mut e = Esp17::new();
    e.write_pmem32(0, word(0x14, 3, 0, 0xff, 0));
    e.write_pmem32(3, word(0x34, 0xe4, 0, 0, 0));
    e.write_pmem32(4, word(0x34, 0xc3, 0, 0, 0));
    e.run_program(768);
    e.sync();
    assert_eq!(e.read_dint() & 1, 1, "backward branch preserves the IRQ latch within the clock budget");
}
