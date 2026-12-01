// SPDX-License-Identifier: GPL-3.0-only
//! Engine-neutral image of one chip's complete state.
//!
//! The image holds everything the program and the board can change: both cores' IRAM rings and
//! pipelines, GRAM, the coefficient registers, the mailbox, the ERAM controller and its memory,
//! the decoded-from-host program words, the configuration bytes, the host staging, the IRQ state,
//! the DINT edges not yet drained and the output-cleared frame counter. Derived caches (decoded
//! instructions, nop runs, the ERAM schedule hash, the live coefficient tables) are not in it;
//! the importer rebuilds them. The native engine (`esp-native`) writes and reads the same layout,
//! so a chip can move between the two engines with no loss.
//!
//! Layout, version 1. All integers are little-endian, `flag` and `u8` are one byte (flags are
//! 0 or 1), there is no padding, and the fields follow in this order:
//!
//! ```text
//! u32 version (1), u32 lg2_eram
//! per core c in 0..2 (CoreRuntime):
//!   i32 iram[512], u32 iram_pos,
//!   accumulator A, accumulator B  (Accumulator: i32 acc, i32 hist[3], u32 head, flag output_clear),
//!   u32 pc, i32 pcjumpat, i32 pcjumpto, i32 last_mul_input_a,
//!   u8 last_coefficient_transform, flag last_mul30,
//!   u16 skipfield_pos, u16 skipfield_neg, u8 predicate_ready, u8 predicate_values,
//!   flag compare_pending, flag compare_negative, u8 dint_pin, flag irq1_sign
//! i32 gram[512]
//! i32 mulcoeffs[8]
//! u8 mailbox[4]
//! ERAM controller (SIZE = 2^lg2_eram, or 1 when lg2_eram is 0):
//!   i32 memory[SIZE], u16 packed[SIZE],
//!   i32 read_latch, i32 write_latch, i32 var_offset,
//!   u16 read_packed, u16 read_packed_next, u16 write_packed_next,
//!   u32 pos, u32 effective_addr, u32 imm_offset_acc_next, u32 high_offset, u32 var_offset_next,
//!   i32 write_latch_next,
//!   u64 cycle, u64 cycle_commit, u64 cycle_start_next, u64 cycle_start_current, u64 next_command_cycle,
//!   u8 mode_current, u8 mode_next, flag active_current, flag active_next,
//!   flag short_current, flag short_next, u32 low_effective_addr, i32 read_raw_next,
//!   u8 deferred_command, u8 memory_mode, flag compress, flag static_bus
//! flag irq1_history, flag irq1_request, u8 published_dint, u32 frame_cycle, flag frame_paused
//! u32 words[2][1024] (program aperture, core 0 first)
//! u8 configuration[8], u8 if_mode, u8 staging[4], i32 host_tail_address[2]
//! flag external_clock_present, u8 iram_inhibit, flag conditional_branches,
//! flag irq0_select_core1, flag irq1_select_core1, u32 dint_frame_cycles,
//! flag inhibit_fast_path, u64 inhibited_frames
//! u32 dint_edge_count, then per edge: u16 cycle, u8 before, u8 after
//! ```
//!
//! Upstream keeps at most eight DINT edges per frame; the native exporter refuses to write more,
//! and this importer accepts any count.

use std::fmt;

use crate::esp::{DintEdge, Esp};
use crate::common::PRAM_WORDS;
use crate::runtime::{Accumulator, CoreRuntime, RING_SIZE};

/// Version written and accepted by [`Esp::export_image`] and [`Esp::import_image`].
pub const IMAGE_VERSION: u32 = 1;

/// Why an image could not be imported. The chip is left unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageError {
    /// The image ends before the layout does (`at` is the offset that could not be read).
    Truncated { at: usize },
    /// The image is a different layout version.
    Version(u32),
    /// The image was made for another ERAM size.
    EramSize(u32),
    /// Bytes follow the last field.
    Trailing(usize),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { at } => write!(f, "chip state image is truncated at byte {at}"),
            Self::Version(v) => write!(f, "chip state image version {v} is not supported (expected {IMAGE_VERSION})"),
            Self::EramSize(lg2) => write!(f, "chip state image is for ERAM 2^{lg2}"),
            Self::Trailing(n) => write!(f, "chip state image has {n} trailing bytes"),
        }
    }
}

impl std::error::Error for ImageError {}

/// Little-endian writer for the image layout.
struct Out(Vec<u8>);

impl Out {
    fn bytes(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn flag(&mut self, v: bool) {
        self.0.push(u8::from(v));
    }
    fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
}

/// Little-endian reader for the image layout; every read is bounds-checked.
struct In<'a> {
    data: &'a [u8],
    at: usize,
}

impl In<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], ImageError> {
        let end = self.at.checked_add(N).filter(|&e| e <= self.data.len()).ok_or(ImageError::Truncated { at: self.at })?;
        let mut out = [0u8; N];
        out.copy_from_slice(&self.data[self.at..end]);
        self.at = end;
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, ImageError> {
        Ok(self.take::<1>()?[0])
    }
    fn flag(&mut self) -> Result<bool, ImageError> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> Result<u16, ImageError> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    fn u32(&mut self) -> Result<u32, ImageError> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn i32(&mut self) -> Result<i32, ImageError> {
        Ok(i32::from_le_bytes(self.take()?))
    }
    fn u64(&mut self) -> Result<u64, ImageError> {
        Ok(u64::from_le_bytes(self.take()?))
    }
}

fn write_accumulator(o: &mut Out, a: &Accumulator) {
    o.i32(a.acc);
    for &h in &a.hist {
        o.i32(h);
    }
    o.u32(a.head as u32);
    o.flag(a.output_clear);
}

fn read_accumulator(i: &mut In) -> Result<Accumulator, ImageError> {
    let acc = i.i32()?;
    let hist = [i.i32()?, i.i32()?, i.i32()?];
    let head = i.u32()? as usize;
    let output_clear = i.flag()?;
    Ok(Accumulator { acc, hist, head, output_clear })
}

fn write_core(o: &mut Out, c: &CoreRuntime) {
    for &v in &c.iram {
        o.i32(v);
    }
    o.u32(c.iram_pos);
    write_accumulator(o, &c.acc_a);
    write_accumulator(o, &c.acc_b);
    o.u32(c.pc);
    o.i32(c.pcjumpat);
    o.i32(c.pcjumpto);
    o.i32(c.last_mul_input_a);
    o.u8(c.last_coefficient_transform);
    o.flag(c.last_mul30);
    o.u16(c.skipfield_pos);
    o.u16(c.skipfield_neg);
    o.u8(c.predicate_ready);
    o.u8(c.predicate_values);
    o.flag(c.compare_pending);
    o.flag(c.compare_negative);
    o.u8(c.dint_pin);
    o.flag(c.irq1_sign);
}

fn read_core(i: &mut In) -> Result<CoreRuntime, ImageError> {
    let mut c = CoreRuntime::default();
    for v in &mut c.iram {
        *v = i.i32()?;
    }
    c.iram_pos = i.u32()?;
    c.acc_a = read_accumulator(i)?;
    c.acc_b = read_accumulator(i)?;
    c.pc = i.u32()?;
    c.pcjumpat = i.i32()?;
    c.pcjumpto = i.i32()?;
    c.last_mul_input_a = i.i32()?;
    c.last_coefficient_transform = i.u8()?;
    c.last_mul30 = i.flag()?;
    c.skipfield_pos = i.u16()?;
    c.skipfield_neg = i.u16()?;
    c.predicate_ready = i.u8()?;
    c.predicate_values = i.u8()?;
    c.compare_pending = i.flag()?;
    c.compare_negative = i.flag()?;
    c.dint_pin = i.u8()?;
    c.irq1_sign = i.flag()?;
    Ok(c)
}

impl<const LG2: u32> Esp<LG2> {
    /// The complete chip state in the layout of the module documentation.
    #[must_use]
    pub fn export_image(&self) -> Vec<u8> {
        let rt = &self.rt;
        let eram = &rt.eram;
        let mut o = Out(Vec::with_capacity(6 * eram.memory.len() + 4 * RING_SIZE * 4 + 8 * PRAM_WORDS + 4096));
        o.u32(IMAGE_VERSION);
        o.u32(LG2);
        for core in &rt.core {
            write_core(&mut o, core);
        }
        for &v in &rt.gram {
            o.i32(v);
        }
        for &v in &rt.mulcoeffs {
            o.i32(v);
        }
        o.bytes(&rt.mailbox);

        for &v in &eram.memory {
            o.i32(v);
        }
        for &v in &eram.packed {
            o.u16(v);
        }
        o.i32(eram.read_latch);
        o.i32(eram.write_latch);
        o.i32(eram.var_offset);
        o.u16(eram.read_packed);
        o.u16(eram.read_packed_next);
        o.u16(eram.write_packed_next);
        o.u32(eram.pos);
        o.u32(eram.effective_addr);
        o.u32(eram.imm_offset_acc_next);
        o.u32(eram.high_offset);
        o.u32(eram.var_offset_next);
        o.i32(eram.write_latch_next);
        o.u64(eram.cycle);
        o.u64(eram.cycle_commit);
        o.u64(eram.cycle_start_next);
        o.u64(eram.cycle_start_current);
        o.u64(eram.next_command_cycle);
        o.u8(eram.mode_current);
        o.u8(eram.mode_next);
        o.flag(eram.active_current);
        o.flag(eram.active_next);
        o.flag(eram.short_current);
        o.flag(eram.short_next);
        o.u32(eram.low_effective_addr);
        o.i32(eram.read_raw_next);
        o.u8(eram.deferred_command);
        o.u8(eram.memory_mode);
        o.flag(eram.compress);
        o.flag(eram.static_bus);

        o.flag(rt.irq1_history);
        o.flag(rt.irq1_request);
        o.u8(rt.published_dint);
        o.u32(rt.frame_cycle);
        o.flag(rt.frame_paused);

        for core in &self.words {
            for &w in core {
                o.u32(w);
            }
        }
        o.bytes(&self.configuration);
        o.u8(self.if_mode);
        o.bytes(&self.staging);
        for &t in &self.host_tail_address {
            o.i32(t);
        }
        o.flag(self.external_clock_present);
        o.u8(self.iram_inhibit);
        o.flag(self.conditional_branches);
        o.flag(self.irq0_select_core1);
        o.flag(self.irq1_select_core1);
        o.u32(self.dint_frame_cycles);
        o.flag(self.inhibit_fast_path);
        o.u64(self.inhibited_frames);
        o.u32(self.dint_edges.len() as u32);
        for e in &self.dint_edges {
            o.u16(e.cycle);
            o.u8(e.before);
            o.u8(e.after);
        }
        o.0
    }

    /// Replace the chip state with `image` (see the module documentation). The receive-input
    /// provider installed on the chip is kept; everything else comes from the image, and the
    /// derived caches are rebuilt. On error the chip is unchanged.
    ///
    /// # Errors
    /// Fails if the image is of another version or ERAM size, is truncated, or has trailing bytes.
    pub fn import_image(&mut self, data: &[u8]) -> Result<(), ImageError> {
        let mut next = Self::new();
        let mut i = In { data, at: 0 };
        let version = i.u32()?;
        if version != IMAGE_VERSION {
            return Err(ImageError::Version(version));
        }
        let lg2 = i.u32()?;
        if lg2 != LG2 {
            return Err(ImageError::EramSize(lg2));
        }
        for c in &mut next.rt.core {
            *c = read_core(&mut i)?;
        }
        for v in &mut next.rt.gram {
            *v = i.i32()?;
        }
        for v in &mut next.rt.mulcoeffs {
            *v = i.i32()?;
        }
        next.rt.mailbox = i.take()?;

        let eram = &mut next.rt.eram;
        for v in &mut eram.memory {
            *v = i.i32()?;
        }
        for v in &mut eram.packed {
            *v = i.u16()?;
        }
        eram.read_latch = i.i32()?;
        eram.write_latch = i.i32()?;
        eram.var_offset = i.i32()?;
        eram.read_packed = i.u16()?;
        eram.read_packed_next = i.u16()?;
        eram.write_packed_next = i.u16()?;
        eram.pos = i.u32()?;
        eram.effective_addr = i.u32()?;
        eram.imm_offset_acc_next = i.u32()?;
        eram.high_offset = i.u32()?;
        eram.var_offset_next = i.u32()?;
        eram.write_latch_next = i.i32()?;
        eram.cycle = i.u64()?;
        eram.cycle_commit = i.u64()?;
        eram.cycle_start_next = i.u64()?;
        eram.cycle_start_current = i.u64()?;
        eram.next_command_cycle = i.u64()?;
        eram.mode_current = i.u8()?;
        eram.mode_next = i.u8()?;
        eram.active_current = i.flag()?;
        eram.active_next = i.flag()?;
        eram.short_current = i.flag()?;
        eram.short_next = i.flag()?;
        eram.low_effective_addr = i.u32()?;
        eram.read_raw_next = i.i32()?;
        eram.deferred_command = i.u8()?;
        eram.memory_mode = i.u8()?;
        eram.compress = i.flag()?;
        eram.static_bus = i.flag()?;
        eram.update_mode();

        next.rt.irq1_history = i.flag()?;
        next.rt.irq1_request = i.flag()?;
        next.rt.published_dint = i.u8()?;
        next.rt.frame_cycle = i.u32()?;
        next.rt.frame_paused = i.flag()?;

        for core in &mut next.words {
            for w in core.iter_mut() {
                *w = i.u32()?;
            }
        }
        next.configuration = i.take()?;
        next.if_mode = i.u8()?;
        next.staging = i.take()?;
        for t in &mut next.host_tail_address {
            *t = i.i32()?;
        }
        next.external_clock_present = i.flag()?;
        next.iram_inhibit = i.u8()?;
        next.conditional_branches = i.flag()?;
        next.irq0_select_core1 = i.flag()?;
        next.irq1_select_core1 = i.flag()?;
        next.dint_frame_cycles = i.u32()?;
        next.inhibit_fast_path = i.flag()?;
        next.inhibited_frames = i.u64()?;
        let edges = i.u32()? as usize;
        // Bounded by the bytes left, so a corrupt count cannot ask for a huge allocation.
        if edges > (data.len() - i.at) / 4 {
            return Err(ImageError::Truncated { at: i.at });
        }
        for _ in 0..edges {
            let cycle = i.u16()?;
            let before = i.u8()?;
            let after = i.u8()?;
            next.dint_edges.push(DintEdge { cycle, before, after });
        }
        if i.at != data.len() {
            return Err(ImageError::Trailing(data.len() - i.at));
        }

        // Rebuild the decoded program and the caches, then take over the board's wiring.
        next.restore_derived();
        next.program_generation = self.program_generation.wrapping_add(1);
        next.receive_input = self.receive_input.take();
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Esp19;

    #[test]
    fn export_import_export_is_identical() {
        let mut a = Esp19::new();
        a.set_external_clock(true);
        a.write_pmem32(0, 0x0012_3456);
        a.write_gram(0x0004_0000, 17);
        let image = a.export_image();
        let mut b = Esp19::new();
        b.import_image(&image).expect("import");
        assert!(image == b.export_image(), "image changed on a round trip");
    }

    #[test]
    fn rejects_bad_images_and_keeps_the_chip() {
        let mut chip = Esp19::new();
        chip.write_gram(7, 3);
        let good = chip.export_image();
        assert!(matches!(chip.import_image(&good[..good.len() - 1]), Err(ImageError::Truncated { .. })));
        let mut extra = good.clone();
        extra.push(0);
        assert_eq!(chip.import_image(&extra), Err(ImageError::Trailing(1)));
        let mut version = good.clone();
        version[0] = 9;
        assert_eq!(chip.import_image(&version), Err(ImageError::Version(9)));
        assert_eq!(chip.read_gram(3), 7);
    }
}
