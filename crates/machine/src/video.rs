//! V-Synth XT display controller at physical `0x1800_0000` (SH-4 area 6).
//!
//! The 128 KiB window holds video RAM in its lower part (`0x0_0000..0x1_FFE0`) and eight-bit
//! control registers in the top 32 bytes (`0x1_FFE0 + k` is register `k`).
//!
//! Palette upload protocol used by the firmware: write register `0x15` with the palette index,
//! then write register `0x17` three times (R, G, B; each byte holds a 4-bit component in bits
//! 7..4). The index auto-increments after every third write, and reading `0x15` returns it.

/// Size of the video RAM part of the window, in bytes.
pub const VRAM_LEN: usize = 0x1_FFE0;
/// Size of the whole controller window, in bytes.
pub const WINDOW_LEN: usize = 0x2_0000;
/// Offset of register 0 within the window.
const REG_BASE: usize = VRAM_LEN;
/// Register holding the palette index.
const REG_PAL_INDEX: u8 = 0x15;
/// Register streaming palette components.
const REG_PAL_DATA: u8 = 0x17;

/// Display controller state: video RAM, registers and palette.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Video {
    #[serde(with = "serde_bytes")]
    vram: Vec<u8>,
    regs: [u8; 32],
    #[serde(with = "crate::snapshot::palette")]
    palette: [[u8; 3]; 256],
    pal_index: u8,
    pal_phase: u8,
    /// Number of byte writes received since reset.
    pub writes: u64,
}

impl Default for Video {
    fn default() -> Self {
        Self::new()
    }
}

impl Video {
    /// A controller with cleared VRAM, registers and palette.
    #[must_use]
    pub fn new() -> Self {
        Self {
            vram: vec![0; VRAM_LEN],
            regs: [0; 32],
            palette: [[0; 3]; 256],
            pal_index: 0,
            pal_phase: 0,
            writes: 0,
        }
    }

    /// Read one byte at window offset `off` (physical address minus `0x1800_0000`).
    #[must_use]
    pub fn read8(&mut self, off: u32) -> u8 {
        let off = off as usize;
        if off < VRAM_LEN {
            self.vram[off]
        } else if off < WINDOW_LEN {
            match (off - REG_BASE) as u8 {
                REG_PAL_INDEX => self.pal_index,
                REG_PAL_DATA => 0,
                k => self.regs[usize::from(k)],
            }
        } else {
            0
        }
    }

    /// Write one byte at window offset `off`.
    pub fn write8(&mut self, off: u32, v: u8) {
        self.writes += 1;
        let off = off as usize;
        if off < VRAM_LEN {
            self.vram[off] = v;
        } else if off < WINDOW_LEN {
            let k = (off - REG_BASE) as u8;
            self.regs[usize::from(k)] = v;
            match k {
                REG_PAL_INDEX => {
                    self.pal_index = v;
                    self.pal_phase = 0;
                }
                REG_PAL_DATA => {
                    self.palette[usize::from(self.pal_index)][usize::from(self.pal_phase)] = v;
                    self.pal_phase += 1;
                    if self.pal_phase == 3 {
                        self.pal_phase = 0;
                        self.pal_index = self.pal_index.wrapping_add(1);
                    }
                }
                _ => {}
            }
        }
    }

    /// Read a little-endian 16-bit value at `off`.
    #[must_use]
    pub fn read16(&mut self, off: u32) -> u16 {
        u16::from_le_bytes([self.read8(off), self.read8(off + 1)])
    }

    /// Read a little-endian 32-bit value at `off`.
    #[must_use]
    pub fn read32(&mut self, off: u32) -> u32 {
        u32::from_le_bytes([self.read8(off), self.read8(off + 1), self.read8(off + 2), self.read8(off + 3)])
    }

    /// Write a little-endian 16-bit value at `off`.
    pub fn write16(&mut self, off: u32, v: u16) {
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            self.write8(off + i as u32, b);
        }
    }

    /// Write a little-endian 32-bit value at `off`.
    pub fn write32(&mut self, off: u32, v: u32) {
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            self.write8(off + i as u32, b);
        }
    }

    /// The 32 control registers.
    #[must_use]
    pub fn regs(&self) -> &[u8; 32] {
        &self.regs
    }

    /// The 256-entry palette as `[r, g, b]` component bytes.
    #[must_use]
    pub fn palette(&self) -> &[[u8; 3]; 256] {
        &self.palette
    }

    /// Video RAM contents.
    #[must_use]
    pub fn vram(&self) -> &[u8] {
        &self.vram
    }

    /// Render `width`×`height` 8-bit indexed pixels into `fb` as `0x00RRGGBB`.
    ///
    /// Pixel `(x, y)` is the VRAM byte at `base + y * stride + x`, looked up in the palette.
    /// Bytes outside VRAM read as index 0. Stops early if `fb` is shorter than `width * height`.
    pub fn render(&self, fb: &mut [u32], width: usize, height: usize, base: usize, stride: usize) {
        for y in 0..height {
            let row = base + y * stride;
            for x in 0..width {
                let Some(px) = fb.get_mut(y * width + x) else {
                    return;
                };
                let index = self.vram.get(row + x).copied().unwrap_or(0);
                let [r, g, b] = self.palette[usize::from(index)];
                *px = (u32::from(expand(r)) << 16) | (u32::from(expand(g)) << 8) | u32::from(expand(b));
            }
        }
    }
}

/// Expand a palette component byte (4-bit value in bits 7..4) to eight bits.
const fn expand(b: u8) -> u8 {
    (b & 0xF0) | (b >> 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_palette(v: &mut Video, index: u8, rgb: [u8; 3]) {
        v.write8(u32::from(REG_PAL_INDEX) + REG_BASE as u32, index);
        for c in rgb {
            v.write8(REG_BASE as u32 + u32::from(REG_PAL_DATA), c);
        }
    }

    #[test]
    fn palette_protocol_auto_increments_and_reads_back_index() {
        let mut v = Video::new();
        let idx = REG_BASE as u32 + u32::from(REG_PAL_INDEX);
        let dat = REG_BASE as u32 + u32::from(REG_PAL_DATA);
        v.write8(idx, 0);
        assert_eq!(v.read8(idx), 0);
        v.write8(dat, 0x10);
        v.write8(dat, 0x20);
        assert_eq!(v.read8(idx), 0, "index must not advance before the third component");
        v.write8(dat, 0x30);
        assert_eq!(v.read8(idx), 1, "index advances after the third component");
        assert_eq!(v.palette()[0], [0x10, 0x20, 0x30]);
        assert_eq!(v.read8(dat), 0, "data register reads as zero");
        assert_eq!(v.palette()[1], [0, 0, 0]);
    }

    #[test]
    fn writing_index_resets_phase() {
        let mut v = Video::new();
        set_palette(&mut v, 5, [0xF0, 0, 0]);
        v.write8(REG_BASE as u32 + u32::from(REG_PAL_DATA), 0x40);
        v.write8(REG_BASE as u32 + u32::from(REG_PAL_INDEX), 7);
        assert_eq!(v.read8(REG_BASE as u32 + u32::from(REG_PAL_INDEX)), 7);
        v.write8(REG_BASE as u32 + u32::from(REG_PAL_DATA), 0x11);
        assert_eq!(v.palette()[7], [0x11, 0, 0], "phase restarts at red");
    }

    #[test]
    fn index_wraps_after_255() {
        let mut v = Video::new();
        set_palette(&mut v, 255, [1, 2, 3]);
        assert_eq!(v.read8(REG_BASE as u32 + u32::from(REG_PAL_INDEX)), 0);
        assert_eq!(v.palette()[255], [1, 2, 3]);
    }

    #[test]
    fn plain_registers_and_wide_access() {
        let mut v = Video::new();
        v.write32(REG_BASE as u32 + 0x1, 0x2300_D003);
        assert_eq!(&v.regs()[1..5], &[0x03, 0xD0, 0x00, 0x23]);
        assert_eq!(v.read32(REG_BASE as u32 + 0x1), 0x2300_D003);
        v.write16(0x10, 0xBEEF);
        assert_eq!(v.read16(0x10), 0xBEEF);
        assert_eq!(v.read8(0x10), 0xEF);
        assert_eq!(v.writes, 6, "one count per byte written");
    }

    #[test]
    fn render_expands_palette_and_honours_base_and_stride() {
        let mut v = Video::new();
        set_palette(&mut v, 1, [0x80, 0x40, 0xF0]);
        // Base 4, stride 3: row 0 reads VRAM[4..6] = [1, 0], row 1 reads VRAM[7..9] = [1, 0].
        v.write8(4, 1);
        v.write8(7, 1);
        let mut fb = vec![0xFFFF_FFFF; 4];
        v.render(&mut fb, 2, 2, 4, 3);
        let lit = 0x0088_44FF; // 0x80 -> 0x88, 0x40 -> 0x44, 0xF0 -> 0xFF
        assert_eq!(fb, vec![lit, 0, lit, 0]);
    }

    #[test]
    fn render_tolerates_short_framebuffer() {
        let v = Video::new();
        let mut fb = vec![7u32; 3];
        v.render(&mut fb, 2, 2, 0, 2);
        assert_eq!(fb, vec![0, 0, 0]);
    }
}
