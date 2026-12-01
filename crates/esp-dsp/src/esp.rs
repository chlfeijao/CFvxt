// Rust port of gearmulator source/ronaldo/custom_chips/esp/esp_base.h and the interpreter
// path of esp.h (the Dispatcher with no native engine).
// Upstream: https://github.com/dsp56300/gearmulator (commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab)
// SPDX-License-Identifier: GPL-3.0-only
//
// Board contract, per sample:
//   1. stage inputs with write_gram (or a receive-input provider)
//   2. run_program(clocks) then sync()
//   3. read outputs with read_gram and drain the DINT edges into the MCU
// Host writes are accepted between frames only.

use crate::common::{
    Instr, MODE_COEF_WRITE, MODE_FIELD_WRITE, MODE_PROGRAM_WRITE, MODE_READ_SELECT, PRAM_SIZE, PRAM_WORDS,
    FRAME_CLOCKS, program_word_mask,
};
use crate::runtime::Runtime;

/// One IRQ pin transition, with the DSP clock (frame cycle) it happened at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DintEdge {
    pub cycle: u16,
    pub before: u8,
    pub after: u8,
}

/// Receive-input provider: called with an operand slot (0x00..0x7F, or 0x5F/0x60..0x6F)
/// and returns the 24-bit sample for that slot.
pub type ReceiveInput = Box<dyn FnMut(u8) -> i32 + Send>;

/// The constants of one frame's clock loop, handed to an external engine by [`Esp::begin_frame`]
/// (see the `esp-jit` crate). `end` is the frame cycle the loop stops at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramePlan {
    pub end: u32,
    /// Core running in this frame (`[core0, core1]`).
    pub run: [bool; 2],
    /// IRQ1 pulse window edges, in frame cycles (see `Esp::pulse_edge`).
    pub fall: u32,
    pub rise: u32,
    /// A receive-input provider is installed (its inputs are taken per clock).
    pub receive: bool,
    /// Conditional branches enabled (2003 bit 4).
    pub conditional_branches: bool,
}

/// One ESP. `LG2_ERAM` is the log2 word count of its delay memory (0 for a board without
/// ERAM, 17, 18 or 19), a const generic so the ERAM mask and the "has ERAM" branches fold
/// away in the per-clock loop.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(bound = ""))]
pub struct Esp<const LG2_ERAM: u32> {
    pub(crate) rt: Runtime<LG2_ERAM>,
    /// Raw program words per core (the host aperture: 1024 words per core).
    #[cfg_attr(feature = "serde", serde(with = "words_flat"))]
    pub(crate) words: [[u32; PRAM_WORDS]; 2],
    /// Decoded words, `core * PRAM_WORDS + pc`. Rebuilt from `words` on load.
    #[cfg_attr(feature = "serde", serde(skip, default = "default_instr"))]
    pub(crate) instr: Vec<Instr>,
    pub(crate) configuration: [u8; 8],
    pub(crate) if_mode: u8,
    pub(crate) staging: [u8; 4],
    pub(crate) host_tail_address: [i32; 2],
    pub(crate) external_clock_present: bool,
    pub(crate) iram_inhibit: u8,
    pub(crate) conditional_branches: bool,
    pub(crate) irq0_select_core1: bool,
    pub(crate) irq1_select_core1: bool,
    pub(crate) dint_frame_cycles: u32,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) receive_input: Option<ReceiveInput>,
    pub(crate) dint_edges: Vec<DintEdge>,
    // Interpreter caches and scratch, see interp.rs. Not part of the state: rebuilt on load.
    #[cfg_attr(feature = "serde", serde(skip, default = "default_true"))]
    pub(crate) program_dirty: bool,
    #[cfg_attr(feature = "serde", serde(skip, default = "default_nop_runs"))]
    pub(crate) nop_runs: Box<[[u16; PRAM_WORDS + 1]; 2]>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) has_branch: [bool; 2],
    pub(crate) inhibit_fast_path: bool,
    pub(crate) inhibited_frames: u64,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) inhibited: [bool; 2],
    #[cfg_attr(feature = "serde", serde(skip, default = "default_scratch"))]
    pub(crate) scratch: Box<[[i32; crate::runtime::RING_SIZE]; 2]>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) inhibit: crate::interp::InhibitCache,
    /// Bumped on every program-word change; an engine that compiled the program compares it.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) program_generation: u64,
}

#[cfg(feature = "serde")]
fn default_instr() -> Vec<Instr> {
    vec![Instr::default(); 2 * PRAM_WORDS]
}

#[cfg(feature = "serde")]
const fn default_true() -> bool {
    true
}

#[cfg(feature = "serde")]
fn default_nop_runs() -> Box<[[u16; PRAM_WORDS + 1]; 2]> {
    Box::new([[0; PRAM_WORDS + 1]; 2])
}

#[cfg(feature = "serde")]
fn default_scratch() -> Box<[[i32; crate::runtime::RING_SIZE]; 2]> {
    Box::new([[0; crate::runtime::RING_SIZE]; 2])
}

/// Serde adapter for the two 1024-word program apertures, stored as one flat sequence.
#[cfg(feature = "serde")]
mod words_flat {
    use super::PRAM_WORDS;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[[u32; PRAM_WORDS]; 2], s: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(v.as_flattened(), s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[[u32; PRAM_WORDS]; 2], D::Error> {
        let flat = Vec::<u32>::deserialize(d)?;
        if flat.len() != 2 * PRAM_WORDS {
            return Err(<D::Error as serde::de::Error>::invalid_length(flat.len(), &"2048 program words"));
        }
        let mut out = [[0u32; PRAM_WORDS]; 2];
        out.as_flattened_mut().copy_from_slice(&flat);
        Ok(out)
    }
}

impl<const LG2_ERAM: u32> Default for Esp<LG2_ERAM> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const LG2_ERAM: u32> Esp<LG2_ERAM> {
    const VALID_ERAM: () = assert!(LG2_ERAM == 0 || (LG2_ERAM >= 17 && LG2_ERAM <= 19), "ERAM log2 size must be 0, 17, 18 or 19");

    /// A chip in its power-on state (the emulator startup profile, see `reset`).
    pub fn new() -> Self {
        let () = Self::VALID_ERAM;
        let mut esp = Self {
            rt: Runtime::default(),
            words: [[0; PRAM_WORDS]; 2],
            instr: vec![Instr::default(); 2 * PRAM_WORDS],
            configuration: [0; 8],
            if_mode: MODE_PROGRAM_WRITE,
            staging: [0; 4],
            host_tail_address: [-1, -1],
            external_clock_present: false,
            iram_inhibit: 0,
            conditional_branches: true,
            irq0_select_core1: false,
            irq1_select_core1: false,
            dint_frame_cycles: FRAME_CLOCKS,
            receive_input: None,
            dint_edges: Vec::new(),
            program_dirty: true,
            nop_runs: Box::new([[0; PRAM_WORDS + 1]; 2]),
            has_branch: [false; 2],
            inhibit_fast_path: true,
            inhibited_frames: 0,
            inhibited: [false; 2],
            scratch: Box::new([[0; crate::runtime::RING_SIZE]; 2]),
            inhibit: crate::interp::InhibitCache::default(),
            program_generation: 0,
        };
        esp.reset();
        esp
    }

    /// Power-on-equivalent reset of the program and the runtime image. Like upstream, it keeps
    /// the board's wiring (external clock, receive provider, DINT frame length) and the DINT
    /// edges not yet drained.
    pub fn reset(&mut self) {
        self.words = [[0; PRAM_WORDS]; 2];
        self.program_generation = self.program_generation.wrapping_add(1);
        self.instr.fill(Instr::default());
        self.staging = [0; 4];
        self.if_mode = MODE_PROGRAM_WRITE;
        // Emulator startup profile, not a claim about power-on register values.
        self.configuration = [0xaa, 0, 0x90, 0x54, 0xc7, 0, 0, 0];
        self.host_tail_address = [-1, -1];
        self.iram_inhibit = 0;
        self.conditional_branches = true;
        self.irq0_select_core1 = false;
        self.irq1_select_core1 = false;
        self.rt.reset();
        self.rt.eram.configure_memory(self.configuration[3]);
        self.rt.eram.configure_bus(self.configuration[5]);
        self.program_dirty = true;
        self.inhibit.invalidate();
    }

    /// Host bus write: byte lane `address & 3` of a 14-bit address. Byte 3 commits the word.
    pub fn host_write(&mut self, address: u32, value: u8) {
        let address = address & 0x3fff;
        let entering_rotation_hold = address == 0x2001 && (value & 0x40) != 0 && (self.configuration[1] & 0x40) == 0;
        if (0x2000..=0x2007).contains(&address) {
            self.configuration[(address - 0x2000) as usize] = value;
        }
        if address == 0x2005 {
            self.iram_inhibit = (value >> 5) & 3;
            for c in 0..2 {
                let clear = self.iram_inhibit & (1 << c) != 0;
                self.rt.core[c].acc_a.output_clear = clear;
                self.rt.core[c].acc_b.output_clear = clear;
                if clear {
                    self.rt.core[c].iram.fill(0);
                }
            }
            self.rt.eram.configure_bus(value);
        }
        if address == 0x2001 {
            if entering_rotation_hold {
                self.rt.freeze_cores();
                self.rt.eram.freeze();
            }
            self.irq0_select_core1 = value & 0x10 != 0;
            self.irq1_select_core1 = value & 0x20 != 0;
            return;
        }
        if address == 0x2003 {
            self.if_mode = value & 3;
            self.conditional_branches = value & 0x10 != 0;
            self.rt.eram.configure_memory(value);
            return;
        }
        if address >= 0x2000 {
            return;
        }
        self.staging[(address & 3) as usize] = value;
        if address & 3 != 3 {
            return;
        }
        self.commit_host_word(address);
    }

    /// Host bus read: byte lane `address & 3` of `read_host_reg`.
    pub fn host_read(&self, address: u32) -> u8 {
        (self.read_host_reg() >> ((address & 3) * 8)) as u8
    }

    /// The 32-bit host read register: the mailbox, or the running core's delayed saturated
    /// accumulator when 2004 bits 4/5 select it.
    pub fn read_host_reg(&self) -> u32 {
        if self.configuration[4] & 0x30 != 0 && self.if_mode != MODE_PROGRAM_WRITE {
            let core = usize::from(self.configuration[4] & 0x20 != 0);
            let value = self.rt.core[core].acc_a.pipeline_sat24() as u32;
            return if self.if_mode == MODE_COEF_WRITE { value & !0x3ff } else { value };
        }
        u32::from_le_bytes(self.rt.mailbox)
    }

    /// Direct program access (tests, tools, boards without a host bus). `byte_address` is a
    /// byte offset into the 2 x 4096-byte aperture.
    pub fn write_pmem(&mut self, byte_address: u16, value: u8) {
        let value = if byte_address & 3 == 3 { value & if byte_address < 0x1000 { 0 } else { 0x0f } } else { value };
        let index = u32::from(byte_address >> 2);
        let shift = u32::from(byte_address & 3) * 8;
        let word = self.word_at(index);
        self.set_word(index, (word & !(0xffu32 << shift)) | (u32::from(value) << shift));
    }

    /// Writes one whole program word (word index 0..767 core 0, 1024..1791 core 1).
    pub fn write_pmem32(&mut self, word_index: u16, value: u32) {
        self.set_word(u32::from(word_index), value);
    }

    /// Byte `byte_offset` of the program aperture, little-endian.
    pub fn read_pram(&self, byte_offset: usize) -> u8 {
        (self.word_at((byte_offset >> 2) as u32) >> ((byte_offset & 3) * 8)) as u8
    }

    /// Program word `index` as stored (core 0 below 1024, core 1 from 1024).
    pub fn read_pmem32(&self, index: u32) -> u32 {
        self.word_at(index)
    }

    /// Decoded instruction at `pc` of `core`.
    pub fn instruction(&self, core: usize, pc: usize) -> &Instr {
        &self.instr[core * PRAM_WORDS + pc]
    }

    /// Configuration byte `index & 7` (2000..2007 as written by the host).
    pub fn config(&self, index: usize) -> u8 {
        self.configuration[index & 7]
    }

    /// Start (or stop) the external DSP clock source.
    pub fn set_external_clock(&mut self, present: bool) {
        self.external_clock_present = present;
    }

    /// Frame length used for the IRQ1 pulse window (768 by default, see `interp::pulse_edges`).
    pub fn set_dint_frame_cycles(&mut self, cycles: u32) {
        self.dint_frame_cycles = cycles;
    }

    /// Install the receive-input provider, called by the frame for each input slot.
    pub fn set_receive_input(&mut self, input: impl FnMut(u8) -> i32 + Send + 'static) {
        self.receive_input = Some(Box::new(input));
    }

    pub fn clear_receive_input(&mut self) {
        self.receive_input = None;
    }

    /// Initial ERAM codec selection, until the host writes 2003.
    pub fn set_eram_compression(&mut self, compress: bool) {
        self.rt.eram.set_compression(compress);
    }

    pub fn is_eram_compression(&self) -> bool {
        self.rt.eram.compress
    }

    /// Frames with both cores' outputs cleared run their stores only (see `interp`). On by
    /// default; off runs them through the full clock loop.
    pub fn set_inhibit_fast_path(&mut self, enable: bool) {
        self.inhibit_fast_path = enable;
    }

    /// Frames that took the output-cleared fast path.
    pub fn inhibited_frames(&self) -> u64 {
        self.inhibited_frames
    }

    /// Host-tail window of `core` (the last committed host address), or -1.
    pub fn host_tail(&self, core: usize) -> i32 {
        self.host_tail_address[core & 1]
    }

    pub fn read_gram(&self, offset: u8) -> i32 {
        self.rt.read_gram(u32::from(offset))
    }

    pub fn write_gram(&mut self, value: i32, offset: u8) {
        self.rt.write_gram(value, u32::from(offset));
    }

    pub fn read_iram(&self, core: usize, offset: u8) -> i32 {
        self.rt.core[core & 1].read_iram(u32::from(offset))
    }

    pub fn write_iram(&mut self, core: usize, value: i32, offset: u8) {
        self.rt.core[core & 1].write_iram(value, u32::from(offset));
    }

    /// Current IRQ pin levels: bit0 IRQ0, bit1 IRQ1 (idle high).
    pub fn read_dint(&self) -> u8 {
        self.rt.published_dint
    }

    /// DINT edges recorded since the last drain, in order (uncapped; upstream keeps only the
    /// first eight in its array but fires its callback for all of them).
    pub fn dint_edges(&self) -> &[DintEdge] {
        &self.dint_edges
    }

    /// Take the recorded DINT edges, the board's replay into the MCU.
    pub fn drain_dint_edges(&mut self) -> std::vec::Drain<'_, DintEdge> {
        self.dint_edges.drain(..)
    }

    /// Read-only view of the runtime image (cores, GRAM, coefficient registers, ERAM state).
    pub fn runtime(&self) -> &Runtime<LG2_ERAM> {
        &self.rt
    }

    /// Mutable view of the runtime image, for an engine that runs the clock loop itself.
    pub fn runtime_mut(&mut self) -> &mut Runtime<LG2_ERAM> {
        &mut self.rt
    }

    /// Counts program-word changes (host writes and `reset`). Two equal values mean the decoded
    /// program is the same.
    pub fn program_generation(&self) -> u64 {
        self.program_generation
    }

    /// Conditional-branch configuration (2003 bit 4) as the clock loop reads it.
    pub fn conditional_branches(&self) -> bool {
        self.conditional_branches
    }

    /// `word_at` for the whole aperture; the core select is bit 10 of the index.
    /// Rebuild the derived state after a deserialise: decoded words and the program caches.
    pub fn restore_derived(&mut self) {
        for core in 0..2 {
            for pc in 0..PRAM_WORDS {
                self.instr[core * PRAM_WORDS + pc] = Instr::decode(self.words[core][pc]);
            }
        }
        self.program_dirty = true;
        self.inhibit.invalidate();
    }

    pub(crate) fn word_at(&self, index: u32) -> u32 {
        self.words[((index >> 10) & 1) as usize][(index & 0x3ff) as usize]
    }

    pub(crate) fn set_word(&mut self, index: u32, value: u32) {
        let core = ((index >> 10) & 1) as usize;
        let pc = (index & 0x3ff) as usize;
        let value = value & program_word_mask(index as usize);
        if self.words[core][pc] == value {
            return;
        }
        self.words[core][pc] = value;
        self.instr[core * PRAM_WORDS + pc] = Instr::decode(value);
        self.program_dirty = true;
        self.program_generation = self.program_generation.wrapping_add(1);
    }

    fn commit_host_word(&mut self, address: u32) {
        let addr = address >> 2;
        let sel = ((addr >> 10) & 1) as usize;
        // Byte 3 commits the selection in every mode; 2003.bit3 also selects the other core's
        // host-tail window, including read select.
        self.host_tail_address[sel] = (addr & 0x3ff) as i32;
        if self.configuration[3] & 8 != 0 {
            self.host_tail_address[1 - sel] = (addr & 0x3ff) as i32;
        }
        if self.if_mode == MODE_READ_SELECT {
            self.rt.mailbox = self.word_at(addr).to_le_bytes();
            return;
        }
        let count: u32 = match self.if_mode {
            MODE_PROGRAM_WRITE => 1,
            MODE_COEF_WRITE => 2,
            _ => 5,
        };
        if addr + count > 2 * PRAM_WORDS as u32 {
            return;
        }
        // Packed writes stop advancing at the last executable word.
        let word_address = |offset: u32| -> u32 {
            let pc = addr & 0x3ff;
            if (pc as usize) < PRAM_SIZE {
                (addr & 0x400)
                    | if pc + offset < PRAM_SIZE as u32 - 1 { pc + offset } else { PRAM_SIZE as u32 - 1 }
            } else {
                addr + offset
            }
        };
        let mut w = [0u32; 5];
        for (i, slot) in w.iter_mut().enumerate().take(count as usize) {
            *slot = self.word_at(word_address(i as u32));
        }
        let b = self.staging;
        match self.if_mode {
            MODE_PROGRAM_WRITE => w[0] = u32::from_le_bytes(b),
            MODE_COEF_WRITE => {
                w[0] = (w[0] & !0x3ff) | u32::from(b[0]) | ((u32::from(b[1]) & 3) << 8);
                w[1] = (w[1] & !0x3ff) | (u32::from(b[1]) >> 2) | ((u32::from(b[2]) & 15) << 6);
            }
            _ => {
                debug_assert_eq!(self.if_mode, MODE_FIELD_WRITE);
                let fields = [
                    u32::from(b[0] >> 3),
                    u32::from(b[1] & 31),
                    u32::from(b[1] >> 5) | ((u32::from(b[2]) & 3) << 3),
                    (u32::from(b[2]) >> 2) & 31,
                    u32::from(b[2] >> 7) | ((u32::from(b[3]) & 15) << 1),
                ];
                for i in 0..count as usize {
                    w[i] = (w[i] & !(31 << 23)) | (fields[i] << 23);
                }
            }
        }
        // 2003.bit3 broadcasts the addressed core's read/modify/write result to both cores.
        let copies = if self.configuration[3] & 8 != 0 { 2 } else { 1 };
        for copy in 0..copies {
            let flip = if copy == 1 { 0x400 } else { 0 };
            for (i, value) in w.iter().enumerate().take(count as usize) {
                self.set_word(word_address(i as u32) ^ flip, *value);
            }
        }
    }

    pub(crate) fn dsp_clock_running(&self) -> bool {
        self.external_clock_present || (self.configuration[2] & 0x80) != 0
    }

    pub(crate) fn core_running(&self, core: usize) -> bool {
        (self.configuration[4] & (0x40 << core)) != 0
            && !self.rt.frame_paused
            && (core != 0 || (self.configuration[2] & 1) == 0)
    }
}
