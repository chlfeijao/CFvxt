// Rust port of gearmulator source/ronaldo/custom_chips/esp/esp_common.h
// Upstream: https://github.com/dsp56300/gearmulator (commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab)
// SPDX-License-Identifier: GPL-3.0-only
//
// Roland ESP (TC170C140AF) effects DSP. The chip contract is doc/esp/README.md in the
// upstream project. The engines run a whole frame per call: host writes land on frame
// boundaries and the IRQ pins are reported as per-frame edges the board replays.

/// Sign-extend the low `N` bits. The shift is done on unsigned bits, as upstream does, so
/// no overflow case exists for an optimizer to exploit.
#[inline(always)]
pub const fn se<const N: u32>(x: i32) -> i32 {
    (((x as u32) << (32 - N)) as i32) >> (32 - N)
}

/// Executable words per core.
pub const PRAM_SIZE: usize = 768;
/// Host aperture per core (words). A branch can target 768..1023 and that word executes once.
pub const PRAM_WORDS: usize = 1024;
pub const IRAM_SIZE: usize = 256;
pub const IRAM_MASK: u32 = IRAM_SIZE as u32 - 1;
/// Nominal DSP clocks per sample.
pub const FRAME_CLOCKS: u32 = 768;
/// Slots 756/757 are the raw tail, 758..767 the host tail.
pub const NORMAL_DECODE_END: u32 = 756;
pub const ERAM_MASK_FULL: u32 = (1 << 19) - 1;
/// ERAM transaction stage (clocks after the command) at which a transfer commits.
pub const ERAM_COMMIT_STAGE: u64 = 7;
pub const ERAM_COMMIT_STAGE_RAW_SINGLE: u64 = 6;
/// A compressed read shows its arriving low byte at S+5 only when the preceding command is
/// further away than this (see `EramRuntime::tick`).
pub const ERAM_EARLY_READ_HOLD_GAP: u64 = 12;

/// Host transaction selected by 2003 bits 1:0.
pub const MODE_PROGRAM_WRITE: u8 = 0;
pub const MODE_COEF_WRITE: u8 = 1;
pub const MODE_FIELD_WRITE: u8 = 2;
pub const MODE_READ_SELECT: u8 = 3;

/// 2001.bit6 entry transform: each higher hexadecimal digit of a circular position decrements
/// when bit3 of the original lower digit is clear.
pub const fn freeze_position(position: u32, mask: u32) -> u32 {
    let mut result = position & 15;
    let mut shift = 4;
    while shift < 20 {
        let borrow = ((position & (1u32 << (shift - 1))) == 0) as u32;
        result |= (((position >> shift).wrapping_sub(borrow)) & 15) << shift;
        shift += 4;
    }
    result & mask
}

/// Width of a program word: core 0 words are 24 bits, core 1 words also carry the ERAM field.
pub const fn program_word_mask(word_index: usize) -> u32 {
    if word_index < PRAM_WORDS { 0x00ff_ffff } else { 0x0fff_ffff }
}

/// Ordinary right shift selected by word bits 9:8.
pub const fn shift_amount(bits: u32) -> u8 {
    ((0x3567u32 >> ((bits & 3) << 2)) & 15) as u8
}

/// Decoded opcode, ordered so the common arithmetic forms come first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Op {
    /// All-zero word: pipelines advance, nothing else.
    #[default]
    Nop,
    /// 00/04/10/14: A/B (+)= P(I).
    Mac,
    /// 08/0C/18/1C/58/5C: `IRAM[m]` = sat(A|B), then (+)= P(stored).
    StoreSat,
    /// 20/24: source `GRAM[m]`, shift 7/6, A/B by shift bit1.
    GramRead,
    /// 28/2C: `GRAM[m]` = sat(A|B); replace A/B (shift bit1) from I.
    GramStoreReplace,
    /// 30: runtime-coefficient multiply.
    Mul30,
    /// 34: coefficient registers, specials and branches.
    Special,
    /// 38/3C: `GRAM[m]` = sat(A|B); A += P(stored).
    GramStoreAdd,
    /// 40/44: `IRAM[m]` = `raw24(A)`.
    StoreRaw,
    /// 48/4C: `IRAM[m]` = `max(0, sat(A))`.
    StoreRect,
    /// 50: compare.
    Cmp,
    /// 54: ordinary MAC (extra effect unknown).
    Op54,
    /// 60/64/70/74: source (~I) & 7FFFFF.
    Invert,
    /// 68/6C: store sat(A); source folded when >= 0.
    StoreFoldPos,
    /// 78/7C: store sat(A); source folded when < 0.
    StoreFoldNeg,
}

/// One decoded program word, so the raw word is never re-decoded on the hot path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instr {
    /// The raw word (24 bits on core 0, 28 bits on core 1).
    pub word: u32,
    /// Operand 1..4 substitution, 0 when the operand reads IRAM.
    pub constant: i32,
    pub op: Op,
    /// Operand m.
    pub mem: u8,
    /// Resolved ordinary shift.
    pub shift: u8,
    /// Signed immediate coefficient / flag byte.
    pub coef: i8,
    /// Core1 ERAM control field (bits 27:23).
    pub field: u8,
    /// Opcode 34 sub-operation, m & F.
    pub sub: u8,
    /// Opcode 34 coefficient register index (A0..AF) and the cores allowed to write it
    /// (bit0 core0, bit1 core1); zero when not a register write.
    pub coef_index: u8,
    pub coef_write_mask: u8,
    /// Destination accumulator is B.
    pub acc_b: bool,
    /// Replace instead of accumulate.
    pub replace: bool,
    /// Stored/source accumulator is B (store forms).
    pub store_b: bool,
    pub requests_gram: bool,
    /// Opcode 34 control form: m >= C0 or m & CF == 45.
    pub control: bool,
    pub use_constant: bool,
    pub coef_from_b: bool,
}

impl Default for Instr {
    fn default() -> Self {
        Self::decode(0)
    }
}

impl Instr {
    /// Decode one program word, following `esp_common.h`.
    pub fn decode(word: u32) -> Self {
        let w = word & 0x007f_ffff;
        let shift_bits = (w >> 8) & 3;
        let opcode = (w >> 16) & 0x7c;
        let mem = ((w >> 10) & 0xff) as u8;
        let coef_byte = (w & 0xff) as u8;
        let use_constant = (1..=4).contains(&mem);
        let mut i = Self {
            word,
            constant: if use_constant { 0x10i32 << (6 * (u32::from(mem) - 1)) } else { 0 },
            op: Op::Nop,
            mem,
            shift: shift_amount(shift_bits),
            coef: coef_byte as i8,
            field: ((word >> 23) & 31) as u8,
            sub: mem & 0xf,
            coef_index: 0,
            coef_write_mask: 0,
            acc_b: false,
            replace: false,
            store_b: false,
            requests_gram: false,
            control: false,
            use_constant,
            coef_from_b: false,
        };
        // Only an all-zero word is a NOP. A core1 word carrying nothing but ERAM field bits
        // still executes as a zero-product MAC.
        if word == 0 {
            return i;
        }
        let bit_b = shift_bits & 2 != 0;
        let bit_shift_6 = shift_bits & 1 != 0;
        match opcode {
            0x04 => {
                i.op = Op::Mac;
                i.replace = true;
            }
            0x10 => {
                i.op = Op::Mac;
                i.acc_b = true;
            }
            0x14 => {
                i.op = Op::Mac;
                i.acc_b = true;
                i.replace = true;
            }
            0x08 => {
                i.op = Op::StoreSat;
                i.replace = true;
            }
            0x0c => {
                i.op = Op::StoreSat;
                i.replace = true;
                i.store_b = true;
            }
            0x18 => {
                i.op = Op::StoreSat;
                i.replace = true;
                i.acc_b = true;
            }
            0x1c => {
                i.op = Op::StoreSat;
                i.replace = true;
                i.acc_b = true;
                i.store_b = true;
            }
            0x58 => i.op = Op::StoreSat,
            0x5c => {
                i.op = Op::StoreSat;
                i.acc_b = true;
                i.store_b = true;
            }
            0x20 | 0x24 => {
                i.op = Op::GramRead;
                i.acc_b = bit_b;
                i.shift = if bit_shift_6 { 6 } else { 7 };
                i.replace = opcode == 0x24;
                i.requests_gram = true;
            }
            0x28 | 0x2c => {
                i.op = Op::GramStoreReplace;
                i.acc_b = bit_b;
                i.replace = true;
                i.store_b = opcode == 0x2c;
                i.requests_gram = true;
            }
            0x30 => {
                i.op = Op::Mul30;
                i.acc_b = coef_byte & 2 != 0;
                i.replace = coef_byte & 1 == 0;
            }
            0x34 => {
                i.op = Op::Special;
                i.control = mem >= 0xc0 || (mem & 0xcf) == 0x45;
                if i.control {
                    i.acc_b = mem & 0x20 != 0;
                    i.replace = mem & 0x10 != 0;
                }
                if (0xa0..0xb0).contains(&mem) {
                    // Shared reads, owned writes: core1 writes 0..2, core0 writes 3..5.
                    i.coef_index = (mem >> 1) & 7;
                    i.coef_from_b = mem & 1 != 0;
                    i.coef_write_mask = if i.coef_index >= 6 {
                        3
                    } else if i.coef_index < 3 {
                        2
                    } else {
                        1
                    };
                }
            }
            0x38 | 0x3c => {
                i.op = Op::GramStoreAdd;
                i.store_b = opcode == 0x3c;
                i.requests_gram = true;
            }
            0x40 => i.op = Op::StoreRaw,
            0x44 => {
                i.op = Op::StoreRaw;
                i.replace = true;
            }
            0x48 => i.op = Op::StoreRect,
            0x4c => {
                i.op = Op::StoreRect;
                i.replace = true;
            }
            0x50 => {
                i.op = Op::Cmp;
                i.replace = true;
            }
            0x54 => i.op = Op::Op54,
            0x60 | 0x70 => i.op = Op::Invert,
            0x64 | 0x74 => {
                i.op = Op::Invert;
                i.replace = true;
            }
            0x68 => i.op = Op::StoreFoldPos,
            0x6c => {
                i.op = Op::StoreFoldPos;
                i.replace = true;
            }
            0x78 => i.op = Op::StoreFoldNeg,
            0x7c => {
                i.op = Op::StoreFoldNeg;
                i.replace = true;
            }
            // Opcode 00 and, unreachable, every five-bit opcode not listed above.
            _ => i.op = Op::Mac,
        }
        i
    }

    /// True for a branch in an opcode 34 control form.
    #[inline]
    pub fn is_branch(&self) -> bool {
        self.control && self.sub <= 3
    }
}

/// Signed 24-bit value with a signed 14-bit mantissa and a two-bit exponent: the 2003.bit6
/// ERAM codec.
pub const fn pack_eram(value: i32) -> u16 {
    let value = se::<24>(value);
    let mut exponent = 0;
    while exponent < 4 {
        let mantissa = value >> (4 + 2 * exponent);
        if mantissa >= -8192 && mantissa <= 8191 {
            return ((mantissa & 0x3fff) as u16) | ((exponent as u16) << 14);
        }
        exponent += 1;
    }
    0
}

pub const fn unpack_eram(value: u16) -> i32 {
    let mantissa = (value & 0x1fff) as i32 - (value & 0x2000) as i32;
    mantissa * (1 << (4 + 2 * (value >> 14)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_extension() {
        assert_eq!(se::<24>(0x80_0000), -0x80_0000);
        assert_eq!(se::<8>(0xff), -1);
        assert_eq!(se::<30>(0x2000_0000), -0x2000_0000);
    }

    #[test]
    fn shift_table_matches_upstream_nibbles() {
        assert_eq!([0, 1, 2, 3].map(shift_amount), [7, 6, 5, 3]);
    }

    #[test]
    fn eram_codec_uses_the_smallest_exponent() {
        assert_eq!(unpack_eram(0x0fff), 4095 * 16);
        assert_eq!(pack_eram(4095 * 16), 0x0fff);
        assert_eq!(pack_eram(-8192 * 16), 0x2000);
        assert_eq!(unpack_eram(0x2000 & 0x3fff), -8192 * 16);
    }
}
