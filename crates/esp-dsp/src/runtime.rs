// Rust port of gearmulator source/ronaldo/custom_chips/esp/esp_runtime.h
// Upstream: https://github.com/dsp56300/gearmulator (commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab)
// SPDX-License-Identifier: GPL-3.0-only
//
// The per-frame runtime image of one ESP: everything the running program mutates.

use crate::common::{
    ERAM_COMMIT_STAGE, ERAM_COMMIT_STAGE_RAW_SINGLE, ERAM_EARLY_READ_HOLD_GAP, ERAM_MASK_FULL, IRAM_MASK, IRAM_SIZE,
    freeze_position, pack_eram, se, unpack_eram,
};

/// IRAM and GRAM are mirrored rings: logical slot `a` lives at index `a` when `a >= position`,
/// else at `a + IRAM_SIZE`, so `position + mem` never wraps for mem in 0..255 and every slot is
/// addressed with an offset from `position`. A position change relocates the slots whose home
/// moves: one word per decrement, a block copy on the wrap, a full re-layout for the freeze.
pub const RING_SIZE: usize = 2 * IRAM_SIZE;

#[inline(always)]
const fn ring_slot(logical: u32, position: u32) -> usize {
    (if logical >= position { logical } else { logical + IRAM_SIZE as u32 }) as usize
}

fn relocate_ring(ring: &mut [i32; RING_SIZE], old_pos: u32, new_pos: u32) {
    if new_pos == old_pos {
        return;
    }
    if new_pos == old_pos.wrapping_sub(1) {
        ring[new_pos as usize] = ring[new_pos as usize + IRAM_SIZE];
        return;
    }
    if old_pos == 0 && new_pos == IRAM_MASK {
        // Upstream copies IRAM_MASK (255) words here, not 256: slot 255 keeps its home.
        ring.copy_within(0..IRAM_MASK as usize, IRAM_SIZE);
        return;
    }
    let mut logical = [0i32; IRAM_SIZE];
    for (a, slot) in logical.iter_mut().enumerate() {
        *slot = ring[ring_slot(a as u32, old_pos)];
    }
    for (a, value) in logical.iter().enumerate() {
        ring[ring_slot(a as u32, new_pos)] = *value;
    }
}

/// Signed 30-bit wrapping accumulator with the three-clock delay line every consumer reads
/// from. `output_clear` models 2005 bits 5/6 (zero exports).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Accumulator {
    pub acc: i32,
    pub hist: [i32; 3],
    pub head: usize,
    pub output_clear: bool,
}

impl Accumulator {
    pub const DELAY: usize = 3;

    pub fn reset(&mut self) {
        *self = Self::default();
    }
    #[inline(always)]
    pub fn set(&mut self, value: i32) {
        self.acc = se::<30>(value);
    }
    #[inline(always)]
    pub fn add(&mut self, value: i32) {
        self.acc = se::<30>(self.acc.wrapping_add(value));
    }
    pub fn raw_full(&self) -> i32 {
        self.acc
    }
    pub fn pipeline_raw_full(&self) -> i32 {
        self.hist[self.head]
    }
    pub fn pipeline_output_full(&self) -> i32 {
        if self.output_clear { 0 } else { self.hist[self.head] }
    }
    pub fn pipeline_sat24(&self) -> i32 {
        self.pipeline_output_full().clamp(-0x80_0000, 0x7f_ffff)
    }
    pub fn pipeline_raw24(&self) -> i32 {
        se::<24>(self.pipeline_output_full())
    }
    /// Rotate the delay line so that `head` is 0. Every access is relative to `head`, so the line
    /// behaves identically; both engines do this at each `run_program` call, which keeps their
    /// states bit-identical and lets compiled frames (which assume head 0) start from any phase.
    pub fn normalize_head(&mut self) {
        if self.head != 0 {
            let h = self.head;
            self.hist = [self.hist[h % 3], self.hist[(h + 1) % 3], self.hist[(h + 2) % 3]];
            self.head = 0;
        }
    }
    #[inline(always)]
    pub fn store_pipeline(&mut self) {
        self.hist[self.head] = self.acc;
        self.head = (self.head + 1) % Self::DELAY;
    }
    /// `k >= 3` pipeline steps with an unchanged accumulator: the history is entirely the current
    /// value and the head position is what it would be.
    pub fn fast_forward(&mut self, k: u32) {
        self.hist = [self.acc; 3];
        self.head = (self.head + k as usize) % Self::DELAY;
    }
}

/// One core's private state: its IRAM ring and pipeline, program counter, branch and CMP pipes.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CoreRuntime {
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_arr"))]
    pub iram: [i32; RING_SIZE],
    pub iram_pos: u32,
    pub acc_a: Accumulator,
    pub acc_b: Accumulator,
    pub pc: u32,
    /// Pending branch: redirect to `pcjumpto` when `pc` reaches `pcjumpat` (-1 when idle).
    pub pcjumpat: i32,
    pub pcjumpto: i32,
    /// Retained multiplicand (DMAC, tail).
    pub last_mul_input_a: i32,
    pub last_coefficient_transform: u8,
    pub last_mul30: bool,
    /// CMP predicate pipeline (see `interp::finish_condition`).
    pub skipfield_pos: u16,
    pub skipfield_neg: u16,
    pub predicate_ready: u8,
    pub predicate_values: u8,
    pub compare_pending: bool,
    pub compare_negative: bool,
    /// IRQ latches written by opcode 34 sub-operations 4 and 5.
    pub dint_pin: u8,
    pub irq1_sign: bool,
}

impl Default for CoreRuntime {
    fn default() -> Self {
        Self {
            iram: [0; RING_SIZE],
            iram_pos: 0,
            acc_a: Accumulator::default(),
            acc_b: Accumulator::default(),
            pc: 0,
            pcjumpat: -1,
            pcjumpto: -1,
            last_mul_input_a: 0,
            last_coefficient_transform: 0,
            last_mul30: false,
            skipfield_pos: 0,
            skipfield_neg: 0,
            predicate_ready: 0,
            predicate_values: 0,
            compare_pending: false,
            compare_negative: false,
            dint_pin: 0,
            irq1_sign: false,
        }
    }
}

impl CoreRuntime {
    pub fn reset(&mut self) {
        self.iram.fill(0);
        self.iram_pos = 0;
        self.pc = 0;
        self.pcjumpat = -1;
        self.pcjumpto = -1;
        self.last_mul_input_a = 0;
        self.last_coefficient_transform = 0;
        self.last_mul30 = false;
        self.skipfield_pos = 0;
        self.skipfield_neg = 0;
        self.predicate_ready = 0;
        self.predicate_values = 0;
        self.compare_pending = false;
        self.compare_negative = false;
        self.dint_pin = 0;
        self.irq1_sign = false;
        self.acc_a.reset();
        self.acc_b.reset();
    }

    /// Frame boundary: program counter back to 0, IRAM ring advances one slot unless frozen.
    pub fn sync(&mut self, advance_memory: bool) {
        self.pc = 0;
        if !advance_memory {
            return;
        }
        let before = self.iram_pos;
        self.iram_pos = self.iram_pos.wrapping_sub(1) & IRAM_MASK;
        relocate_ring(&mut self.iram, before, self.iram_pos);
    }

    pub fn freeze(&mut self) {
        let before = self.iram_pos;
        self.iram_pos = freeze_position(self.iram_pos, IRAM_MASK);
        relocate_ring(&mut self.iram, before, self.iram_pos);
    }

    #[inline(always)]
    pub fn ring_index(&self, offset: u32) -> usize {
        (self.iram_pos + (offset & IRAM_MASK)) as usize
    }
    #[inline(always)]
    pub fn read_iram(&self, offset: u32) -> i32 {
        self.iram[self.ring_index(offset)]
    }
    #[inline(always)]
    pub fn write_iram(&mut self, value: i32, offset: u32) {
        let index = self.ring_index(offset);
        self.iram[index] = value;
    }
    /// Predicate state that a NOP run cannot fast-forward through.
    #[inline(always)]
    pub fn predicate_idle(&self) -> bool {
        !self.compare_pending && self.predicate_ready == 0
    }
}

/// ERAM controller (command collection, address formation and the transfer schedule of the
/// delay memory) with `2^LG2` words of storage. `LG2 == 0` is the board without an ERAM: the
/// controller state still exists (the host can write its latches) but never advances.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EramRuntime<const LG2: u32> {
    /// Decoded samples, 2^LG2 words (1 word when LG2 is 0).
    pub memory: Box<[i32]>,
    /// Compressed-mode shadow: `packed[i] == pack_eram(memory[i])` is *not* an invariant (phase
    /// merges can leave non-canonical codes), so the 16-bit code is kept as the source of truth
    /// while compressed. Rebuilt on entering compressed mode, as upstream.
    pub packed: Box<[u16]>,

    pub read_latch: i32,
    pub write_latch: i32,
    pub var_offset: i32,
    pub read_packed: u16,
    pub read_packed_next: u16,
    pub write_packed_next: u16,
    pub pos: u32,
    pub effective_addr: u32,
    /// Diagnostics: OR and maximum of every 19-bit effective address formed (not snapshotted).
    #[cfg_attr(feature = "serde", serde(skip))]
    pub addr_seen_or: u32,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub addr_seen_max: u32,
    pub imm_offset_acc_next: u32,
    pub high_offset: u32,
    pub var_offset_next: u32,
    pub write_latch_next: i32,
    pub cycle: u64,
    pub cycle_commit: u64,
    pub cycle_start_next: u64,
    pub cycle_start_current: u64,
    pub next_command_cycle: u64,
    pub mode_current: u8,
    pub mode_next: u8,
    pub active_current: bool,
    pub active_next: bool,
    pub short_current: bool,
    pub short_next: bool,
    pub low_effective_addr: u32,
    pub read_raw_next: i32,
    pub deferred_command: u8,
    /// Configuration-derived (2003 bits 6:5, 2005 bit4).
    pub memory_mode: u8,
    pub compress: bool,
    pub static_bus: bool,
    pub raw_split: bool,
    pub raw_single: bool,
    pub extended: bool,
    pub spacing: u32,
}

impl<const LG2: u32> EramRuntime<LG2> {
    /// Words of ERAM storage.
    pub const SIZE: usize = if LG2 == 0 { 1 } else { 1usize << LG2 };
    const MASK: u32 = (Self::SIZE - 1) as u32;

    pub fn new() -> Self {
        Self {
            memory: vec![0; Self::SIZE].into_boxed_slice(),
            packed: vec![0; Self::SIZE].into_boxed_slice(),
            read_latch: 0,
            write_latch: 0,
            var_offset: 0,
            read_packed: 0,
            read_packed_next: 0,
            write_packed_next: 0,
            pos: 0,
            effective_addr: 0,
            addr_seen_or: 0,
            addr_seen_max: 0,
            imm_offset_acc_next: 0,
            high_offset: 0,
            var_offset_next: 0,
            write_latch_next: 0,
            cycle: 0,
            cycle_commit: 0,
            cycle_start_next: 0,
            cycle_start_current: 0,
            next_command_cycle: 0,
            mode_current: 0,
            mode_next: 0,
            active_current: false,
            active_next: false,
            short_current: false,
            short_next: false,
            low_effective_addr: 0,
            read_raw_next: 0,
            deferred_command: 0,
            memory_mode: 0x40,
            compress: true,
            static_bus: false,
            raw_split: false,
            raw_single: false,
            extended: false,
            spacing: 5,
        }
    }

    pub fn reset(&mut self) {
        self.memory.fill(0);
        self.packed.fill(0);
        self.read_latch = 0;
        self.write_latch = 0;
        self.var_offset = 0;
        self.read_packed = 0;
        self.read_packed_next = 0;
        self.write_packed_next = 0;
        self.pos = 0;
        self.effective_addr = 0;
        self.imm_offset_acc_next = 0;
        self.high_offset = 0;
        self.var_offset_next = 0;
        self.write_latch_next = 0;
        self.cycle = 0;
        self.cycle_commit = 0;
        self.cycle_start_next = 0;
        self.cycle_start_current = 0;
        self.next_command_cycle = 0;
        self.mode_current = 0;
        self.mode_next = 0;
        self.active_current = false;
        self.active_next = false;
        self.short_current = false;
        self.short_next = false;
        self.low_effective_addr = 0;
        self.read_raw_next = 0;
        self.deferred_command = 0;
    }

    pub fn configure_memory(&mut self, config_2003: u8) {
        self.memory_mode = config_2003 & 0x60;
        self.set_compression(config_2003 & 0x40 != 0);
    }

    pub fn set_compression(&mut self, enable: bool) {
        if enable && !self.compress {
            self.rebuild_packed();
        }
        self.compress = enable;
        self.update_mode();
    }

    fn rebuild_packed(&mut self) {
        for (code, value) in self.packed.iter_mut().zip(self.memory.iter()) {
            *code = pack_eram(*value);
        }
    }

    pub fn configure_bus(&mut self, config_2005: u8) {
        self.static_bus = config_2005 & 0x10 != 0;
        self.update_mode();
    }

    pub(crate) fn update_mode(&mut self) {
        self.raw_split = !self.compress && self.memory_mode == 0x20;
        self.raw_single = !self.compress && self.memory_mode == 0;
        self.extended = self.static_bus || self.memory_mode == 0x60;
        self.spacing = if self.memory_mode == 0x60 || (self.static_bus && self.raw_split) {
            8
        } else if self.raw_single && !self.static_bus {
            4
        } else {
            5
        };
    }

    #[inline(always)]
    pub fn active(&self) -> bool {
        self.active_current || self.active_next
    }
    pub fn raw_split(&self) -> bool {
        self.raw_split
    }
    pub fn raw_single(&self) -> bool {
        self.raw_single
    }
    pub fn extended_schedule(&self) -> bool {
        self.extended
    }
    pub fn command_spacing(&self) -> u32 {
        self.spacing
    }
    pub fn next_command_cycle(&self) -> u64 {
        self.next_command_cycle
    }

    /// One controller clock; an idle controller only counts.
    #[inline(always)]
    pub fn clock(&mut self, field: u8, accept_command: bool, transfer_enabled: bool) {
        if field == 0 && !self.active() && self.deferred_command == 0 {
            self.cycle = self.cycle.wrapping_add(1);
        } else {
            self.tick(field, accept_command, transfer_enabled);
        }
    }

    pub fn tick_sample(&mut self) {
        self.pos = self.pos.wrapping_sub(1) & ERAM_MASK_FULL;
    }
    pub fn freeze(&mut self) {
        self.pos = freeze_position(self.pos, ERAM_MASK_FULL);
    }

    #[inline(always)]
    fn index(address: u32) -> usize {
        (address & Self::MASK) as usize
    }

    pub fn read_raw(&self, address: u32) -> i32 {
        self.memory[Self::index(address)]
    }

    fn read_packed_at(&self, address: u32) -> u16 {
        if self.compress { self.packed[Self::index(address)] } else { pack_eram(self.memory[Self::index(address)]) }
    }

    fn set_read_packed(&mut self, value: u16) {
        self.read_packed = value;
        self.read_latch = unpack_eram(value);
    }

    fn write_phase(&mut self, address: u32, phase: u32, value: i32) {
        let value = se::<24>(value);
        let index = Self::index(address);
        if self.raw_single() {
            self.memory[index] = value;
        } else if self.compress {
            let m: u16 = if phase != 0 { 0xff00 } else { 0x00ff };
            let code = (self.packed[index] & !m) | (pack_eram(value) & m);
            self.packed[index] = code;
            self.memory[index] = unpack_eram(code);
        } else {
            let m: u32 = if phase != 0 { 0x00ff_f000 } else { 0x0000_0fff };
            self.memory[index] = se::<24>(((self.memory[index] as u32 & !m) | (value as u32 & m)) as i32);
        }
    }

    fn tick_extended_transfer(&mut self, cycle: u64, transfer_enabled: bool) {
        let stage = cycle.wrapping_sub(self.cycle_start_current) as u32;
        let write = (self.mode_current & 0x18) == 0x10;
        let mut shift = 0u32;
        let mut bits = 0u32;
        let mut finish = 10u32;
        if self.static_bus {
            if self.raw_single() {
                if stage == 6 {
                    bits = 24;
                }
                finish = 6;
            } else if stage == 6 || stage == 10 {
                bits = if self.compress { 8 } else { 12 };
                shift = if stage == 10 { bits } else { 0 };
            }
        } else {
            let phase = stage.wrapping_sub(u32::from(write));
            if phase == 5 || phase == 6 || phase == 8 || phase == 9 {
                bits = 4;
                shift = match phase {
                    5 => 0,
                    6 => 1,
                    8 => 2,
                    _ => 3,
                } * 4;
            }
            finish = if write { 10 } else { 9 };
        }
        if bits != 0 && transfer_enabled {
            let m = ((1u32 << bits) - 1) << shift;
            let value: u32 = if write {
                if self.compress { u32::from(pack_eram(self.write_latch)) } else { self.write_latch as u32 }
            } else if self.static_bus {
                if self.compress { u32::from(self.read_packed) } else { self.read_latch as u32 }
            } else {
                u32::from(self.read_packed_at(self.effective_addr))
            };
            if !(self.static_bus && write && (self.raw_single() || self.memory_mode == 0x60)) {
                if self.compress {
                    let merged = ((u32::from(self.read_packed) & !m) | (value & m)) as u16;
                    self.set_read_packed(merged);
                } else {
                    self.read_latch = se::<24>(((self.read_latch as u32 & !m) | (value & m)) as i32);
                }
            }
        }
        if stage >= finish {
            self.active_current = false;
        }
    }

    /// One DSP clock of the controller. `field` is core1's control field this clock (0 when
    /// core1 is not running or past normal decode).
    #[inline(always)]
    fn tick(&mut self, field: u8, accept_command: bool, transfer_enabled: bool) {
        let c = self.cycle;
        self.cycle = self.cycle.wrapping_add(1);
        let accept_command = accept_command && c >= self.next_command_cycle;
        let mut stage1 = c.wrapping_sub(self.cycle_start_next);

        if accept_command && !self.active_next && (field & 0x18) != 0 {
            self.active_next = true;
            self.short_next = false;
            self.mode_next = field;
            self.cycle_start_next = c;
            self.next_command_cycle = c + u64::from(self.command_spacing());
            self.imm_offset_acc_next = 0;
            self.var_offset_next = 0;
            stage1 = 0;
        } else if self.active_next && stage1 <= 4 && stage1 > 0 {
            let shift = ((stage1 - 1) * 5) as u32;
            self.imm_offset_acc_next = self.imm_offset_acc_next.wrapping_add(u32::from(field) << shift);
            let m = (0x1fu32 << shift) & 0x3ffff;
            self.var_offset_next |= ((self.var_offset as u32) >> 12) & m;
        }
        if self.active_next && stage1 == 4 && accept_command && (field & 0x18) != 0 {
            self.deferred_command = field;
        }
        if self.extended_schedule() && self.active_current {
            self.tick_extended_transfer(c, transfer_enabled);
        }

        if !self.extended_schedule() && self.compress && self.active_current && c + 1 == self.cycle_commit {
            if (self.mode_current & 0x18) == 0x10 {
                if transfer_enabled && !self.short_current {
                    self.write_phase(self.low_effective_addr, 0, self.write_latch_next);
                }
                self.write_packed_next = (self.write_packed_next & 0xff) | (pack_eram(self.write_latch) & 0xff00);
                self.set_read_packed(pack_eram(self.write_latch));
            } else {
                self.set_read_packed((self.read_packed_next & 0xff) * 0x101);
            }
        } else if !self.extended_schedule() && self.raw_split() && self.active_current && c + 1 == self.cycle_commit {
            if (self.mode_current & 0x18) == 0x10 {
                if transfer_enabled && !self.short_current {
                    self.write_phase(self.low_effective_addr, 0, self.write_latch_next);
                }
                self.read_latch = se::<24>(self.write_latch);
            } else {
                self.read_latch = se::<24>((self.read_raw_next & 0xfff) * 0x1001);
            }
        }
        if !self.extended_schedule() && self.raw_single() && self.active_current && c == self.cycle_commit {
            if (self.mode_current & 0x18) == 0x10 {
                self.read_latch = se::<24>(self.write_latch);
            }
            self.active_current = false;
        }

        if !self.extended_schedule() && self.active_current && c == self.cycle_commit {
            if (self.mode_current & 0x18) == 0x10 {
                if self.raw_split() {
                    if transfer_enabled {
                        self.write_phase(self.effective_addr, 1, self.write_latch);
                        self.read_latch = se::<24>(
                            (((self.read_latch as u32) & 0xfff) | ((self.write_latch as u32) & 0x00ff_f000)) as i32,
                        );
                    }
                } else if !self.compress {
                    self.write_phase(self.effective_addr, 0, self.write_latch_next);
                } else if transfer_enabled {
                    self.write_packed_next = (self.write_packed_next & 0xff) | (pack_eram(self.write_latch) & 0xff00);
                    self.write_phase(self.effective_addr, 1, self.write_latch);
                    self.set_read_packed((self.read_packed & 0xff) | (self.write_packed_next & 0xff00));
                }
            } else if self.compress {
                if transfer_enabled {
                    let merged = (self.read_packed_at(self.effective_addr) & 0xff00) | (self.read_packed_next & 0xff);
                    self.set_read_packed(merged);
                }
            } else if self.raw_split() {
                if transfer_enabled {
                    self.read_latch = se::<24>(
                        (((self.read_raw(self.effective_addr) as u32) & 0x00ff_f000) | ((self.read_raw_next as u32) & 0xfff))
                            as i32,
                    );
                }
            } else {
                self.read_latch = se::<24>(self.read_raw(self.effective_addr));
            }
            self.active_current = false;
        }

        if self.active_next && stage1 == 5 {
            // Distance to the preceding transaction, for the early-read rule below.
            let previous_gap = self.cycle_start_next.wrapping_sub(self.cycle_start_current);
            self.active_current = true;
            self.mode_current = self.mode_next;
            self.short_current = self.short_next;
            self.cycle_start_current = self.cycle_start_next;
            self.cycle_commit = self.cycle_start_next
                + if self.raw_single() { ERAM_COMMIT_STAGE_RAW_SINGLE } else { ERAM_COMMIT_STAGE };
            self.active_next = false;
            self.write_latch_next = self.write_latch;
            self.write_packed_next = pack_eram(self.write_latch);

            let previous_address = self.effective_addr;
            self.effective_addr = self.pos.wrapping_add(self.imm_offset_acc_next & 0x3ffff);
            if (self.mode_next & 0x18) == 0x18 {
                let mut position_mask = 0u32;
                for bit in [0u32, 5, 10, 15] {
                    if self.imm_offset_acc_next & (1 << bit) != 0 {
                        position_mask |= 0x1f << bit;
                    }
                }
                self.effective_addr = (self.pos & !position_mask)
                    .wrapping_add(self.var_offset_next)
                    .wrapping_add((self.imm_offset_acc_next >> 1) & 1);
                self.high_offset = self.imm_offset_acc_next & 0x100;
            }
            if self.high_offset != 0 {
                self.effective_addr = self.effective_addr.wrapping_add(0x40000);
            }
            self.effective_addr &= ERAM_MASK_FULL;
            self.addr_seen_or |= self.effective_addr;
            self.addr_seen_max = self.addr_seen_max.max(self.effective_addr);
            self.low_effective_addr = if transfer_enabled {
                self.effective_addr
            } else {
                (previous_address & !0x1ff) | (self.effective_addr & 0x1ff)
            };
            if self.extended_schedule() {
                self.tick_extended_transfer(c, transfer_enabled);
            } else if self.raw_single() {
                let write = (self.mode_current & 0x18) == 0x10;
                if transfer_enabled {
                    if write {
                        self.write_phase(self.effective_addr, 0, self.write_latch_next);
                    }
                    let source = if write { self.write_latch_next } else { self.read_raw(self.effective_addr) };
                    self.read_latch = se::<24>(source);
                }
                if !write {
                    self.active_current = false;
                }
            } else if self.compress && (self.mode_current & 0x18) == 0x10 {
                self.set_read_packed((self.read_packed & 0xff00) | (self.write_packed_next & 0xff));
            } else if self.compress {
                self.read_packed_next = self.read_packed_at(self.low_effective_addr);
                if self.short_current {
                    self.read_packed_next = (self.read_packed_next >> 8) * 0x101;
                }
                // Unmeasured: within ERAM_EARLY_READ_HOLD_GAP of the preceding command the latch
                // keeps the previous word (a two-voice pitch shifter program relies on it).
                if previous_gap > ERAM_EARLY_READ_HOLD_GAP || self.short_current {
                    self.set_read_packed((self.read_packed & 0xff00) | (self.read_packed_next & 0xff));
                }
            } else if self.raw_split() {
                let write = (self.mode_current & 0x18) == 0x10;
                self.read_raw_next = if write { self.write_latch_next } else { self.read_raw(self.low_effective_addr) };
                self.read_latch = se::<24>(
                    (((self.read_latch as u32) & 0x00ff_f000) | ((self.read_raw_next as u32) & 0xfff)) as i32,
                );
            }
            if self.deferred_command != 0 || (accept_command && (field & 0x18) != 0) {
                self.active_next = true;
                self.short_next = true;
                self.mode_next = if self.deferred_command != 0 { self.deferred_command } else { field };
                self.cycle_start_next = c - u64::from(self.deferred_command != 0);
                self.next_command_cycle = self.cycle_start_next + u64::from(self.command_spacing());
                self.imm_offset_acc_next = if self.deferred_command != 0 { u32::from(field) } else { 0 };
                self.var_offset_next =
                    if self.deferred_command != 0 { ((self.var_offset as u32) >> 12) & 31 } else { 0 };
                self.deferred_command = 0;
            }
        }
    }
}

impl<const LG2: u32> Default for EramRuntime<LG2> {
    fn default() -> Self {
        Self::new()
    }
}

/// The shared image of one chip: both cores, GRAM, the shared coefficient registers, the
/// mailbox, the ERAM controller and the frame-level IRQ state.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Runtime<const LG2: u32> {
    pub core: [CoreRuntime; 2],
    /// Shared, rotates with core 0.
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_arr"))]
    pub gram: [i32; RING_SIZE],
    pub mulcoeffs: [i32; 8],
    /// Opcode 34 sub-op A export / host read select.
    pub mailbox: [u8; 4],
    pub eram: EramRuntime<LG2>,
    pub irq1_history: bool,
    pub irq1_request: bool,
    /// Bit0 IRQ0 level, bit1 IRQ1 level (idle high).
    pub published_dint: u8,
    pub frame_cycle: u32,
    pub frame_paused: bool,
}

impl<const LG2: u32> Default for Runtime<LG2> {
    fn default() -> Self {
        Self {
            core: [CoreRuntime::default(), CoreRuntime::default()],
            gram: [0; RING_SIZE],
            mulcoeffs: [0; 8],
            mailbox: [0; 4],
            eram: EramRuntime::new(),
            irq1_history: false,
            irq1_request: false,
            published_dint: 2,
            frame_cycle: 0,
            frame_paused: false,
        }
    }
}

impl<const LG2: u32> Runtime<LG2> {
    pub fn reset(&mut self) {
        self.core[0].reset();
        self.core[1].reset();
        self.gram.fill(0);
        self.mulcoeffs.fill(0);
        self.mailbox.fill(0);
        self.eram.reset();
        self.irq1_history = false;
        self.irq1_request = false;
        self.published_dint = 2;
        self.frame_cycle = 0;
        self.frame_paused = false;
    }

    pub fn read_gram(&self, offset: u32) -> i32 {
        self.gram[self.core[0].ring_index(offset)]
    }

    pub fn write_gram(&mut self, value: i32, offset: u32) {
        let index = self.core[0].ring_index(offset);
        self.gram[index] = value;
    }

    /// Both cores' positions change together; GRAM follows core 0.
    pub fn sync_cores(&mut self, advance_memory: bool) {
        let before = self.core[0].iram_pos;
        self.core[0].sync(advance_memory);
        self.core[1].sync(advance_memory);
        relocate_ring(&mut self.gram, before, self.core[0].iram_pos);
    }

    pub fn freeze_cores(&mut self) {
        let before = self.core[0].iram_pos;
        self.core[0].freeze();
        self.core[1].freeze();
        relocate_ring(&mut self.gram, before, self.core[0].iram_pos);
    }
}
