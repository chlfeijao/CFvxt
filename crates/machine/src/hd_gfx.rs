//! Live SH-4 2D graphics draw-call interceptor for V-Synth XT OS 2.02 (`vapp1`).
//!
//! This module is a pure read-only observer attached to the emulated CPU/board. It hooks the
//! virtual `Canvas` methods in `vapp1` (vtable at `0x897f_2888`) as the SH-4 executes them and
//! records semantic 2D vector draw commands (`BevelBox`, `FillRect`, `FrameRect`, `HLine`,
//! `VLine`, `Text`, `Bitmap`/`Icon`, `PutPixel`) without altering emulation behavior.

use crate::{Board, Cpu};

/// SH-4 virtual PCs in V-Synth XT OS 2.02 (`vapp1`) graphics engine.
pub mod pc {
    /// Flush dirty backbuffer rows to MMIO VRAM (`0xB800_0000`).
    pub const FLUSH_FRAME: u32 = 0x8931_25f0;
    /// `Canvas::DrawBitmap(canvas, x, y, bitmap_ptr)`.
    pub const DRAW_BITMAP: u32 = 0x8931_d310;
    /// `Canvas::PutPixel(canvas, x, y)`.
    pub const PUT_PIXEL: u32 = 0x8931_dbc0;
    /// `Canvas::DrawHLine(canvas, x1, y, x2)`.
    pub const DRAW_HLINE: u32 = 0x8931_f4f0;
    /// `Canvas::DrawVLine(canvas, x, y1, y2)`.
    pub const DRAW_VLINE: u32 = 0x8931_f580;
    /// `Canvas::FrameRect(canvas, &rect)`.
    pub const FRAME_RECT: u32 = 0x8931_fd60;
    /// `Canvas::FillRect(canvas, &rect)` (also called by `EraseRect` at `0x8931_fef0`).
    pub const FILL_RECT: u32 = 0x8931_fe50;
    /// `Canvas::DrawPanelFrame(canvas, &rect, border_w, raised, ...)`.
    pub const DRAW_PANEL_FRAME: u32 = 0x8932_18d0;
    /// `Canvas::Draw3DBevelBox(canvas, &rect, border_w, raised, bg_color)`.
    pub const DRAW_BEVEL_BOX: u32 = 0x8932_1ad0;
    /// `Canvas::DrawText(canvas, x, y, str_ptr, max_len)`.
    pub const DRAW_TEXT: u32 = 0x8932_1e20;
    /// `GraphicsContext::DrawIconById(gc, x, y, icon_id)`.
    pub const DRAW_ICON_BY_ID: u32 = 0x8932_4660;

    /// All 11 hooked `vapp1` graphics entry PCs (used as JIT block stops when HD recording is active).
    pub const ALL: [u32; 11] = [
        FLUSH_FRAME,
        DRAW_BITMAP,
        PUT_PIXEL,
        DRAW_HLINE,
        DRAW_VLINE,
        FRAME_RECT,
        FILL_RECT,
        DRAW_PANEL_FRAME,
        DRAW_BEVEL_BOX,
        DRAW_TEXT,
        DRAW_ICON_BY_ID,
    ];
}

/// Read-only check for whether V-Synth XT OS 2.02 (`vapp1`) is currently sitting on the top-level
/// `PATCH PLAY` screen with no modal dialog or subscreen open.
///
/// Inspects `vapp1`'s `WindowManager` lists at `0x8991_1b48` (each `0x14` bytes with vtable
/// `0x8975_db24` and item count at `+0x0c`): on `PATCH PLAY`, list 0 (modals) has 0 items while
/// lists 1 and 2 have 1 item each (the persistent top-bar widget). Subscreens (`OSC1`, `TVA`,
/// `MENU`, `LIST`, etc.) populate lists 0..=2 with additional windows.
#[must_use]
pub fn is_patch_play_screen(board: &Board) -> bool {
    const WM_BASE: u32 = 0x8991_1b48;
    const LIST_VTABLE: u32 = 0x8975_db24;
    if read_u32(board, WM_BASE) != LIST_VTABLE
        || read_u32(board, WM_BASE + 0x14) != LIST_VTABLE
        || read_u32(board, WM_BASE + 0x28) != LIST_VTABLE
    {
        return false;
    }
    let modal_count = read_u32(board, WM_BASE + 0x0c);
    let overlay_count = read_u32(board, WM_BASE + 0x14 + 0x0c);
    let screen_count = read_u32(board, WM_BASE + 0x28 + 0x0c);
    modal_count == 0 && overlay_count == 1 && screen_count == 1
}

/// Transparent chroma-key palette index in V-Synth XT `vapp1` bitmap blitters.
const CHROMA_KEY_INDEX: u8 = 0x7c;

/// Inclusive logical LCD rectangle (`0..320` × `0..240`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: i16,
    pub y0: i16,
    pub x1: i16,
    pub y1: i16,
}

impl Rect {
    /// Normalize so `x0 <= x1` and `y0 <= y1`.
    #[must_use]
    pub fn normalized(self) -> Self {
        let (x0, x1) = if self.x0 <= self.x1 { (self.x0, self.x1) } else { (self.x1, self.x0) };
        let (y0, y1) = if self.y0 <= self.y1 { (self.y0, self.y1) } else { (self.y1, self.y0) };
        Self { x0, y0, x1, y1 }
    }

    /// Inclusive width in logical LCD pixels.
    #[must_use]
    pub fn width(self) -> i32 {
        i32::from(self.x1) - i32::from(self.x0) + 1
    }

    /// Inclusive height in logical LCD pixels.
    #[must_use]
    pub fn height(self) -> i32 {
        i32::from(self.y1) - i32::from(self.y0) + 1
    }
}

/// One semantic 2D draw command intercepted from the live SH-4 OS.
#[derive(Clone, Debug)]
pub enum DrawCmd {
    /// Solid filled rectangle.
    FillRect {
        rect: Rect,
        color: [u8; 3],
        raw_color: u32,
        clip: Rect,
    },
    /// 1px rectangle outline.
    FrameRect {
        rect: Rect,
        color: [u8; 3],
        raw_color: u32,
        clip: Rect,
    },
    /// 3D beveled box/button/card (`Draw3DBevelBox`).
    BevelBox {
        rect: Rect,
        border_w: u16,
        raised: bool,
        has_fill: bool,
        bg_color: [u8; 3],
        raw_bg: u32,
        fore_color: [u8; 3],
        clip: Rect,
    },
    /// Panel bevel frame (`DrawPanelFrame`).
    PanelFrame {
        rect: Rect,
        border_w: u16,
        raised: bool,
        color: [u8; 3],
        clip: Rect,
    },
    /// Horizontal line from `(x1, y)` to `(x2, y)` inclusive.
    HLine {
        x1: i16,
        y: i16,
        x2: i16,
        color: [u8; 3],
        raw_color: u32,
        clip: Rect,
    },
    /// Vertical line from `(x, y1)` to `(x, y2)` inclusive.
    VLine {
        x: i16,
        y1: i16,
        y2: i16,
        color: [u8; 3],
        raw_color: u32,
        clip: Rect,
    },
    /// Single pixel plot.
    PutPixel {
        x: i16,
        y: i16,
        color: [u8; 3],
        clip: Rect,
    },
    /// ASCII text string drawn via `Canvas::DrawText`.
    Text {
        x: i16,
        y: i16,
        text: String,
        /// Exact per-character pixel advance widths read from `vapp1`'s live font glyph table.
        char_widths: Vec<u16>,
        font_id: u32,
        font_w: u8,
        font_h: u8,
        text_mode: u32,
        color: [u8; 3],
        raw_color: u32,
        back_color: [u8; 3],
        raw_back: u32,
        clip: Rect,
    },
    /// Bitmap or ROM icon drawn via `Canvas::DrawBitmap` (optionally via `DrawIconById`).
    Bitmap {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        stride: u16,
        bpp: u8,
        icon_id: Option<u16>,
        fore_color: [u8; 3],
        /// Decoded `w * h * 4` RGBA pixels (with chroma-key `0x7c` made transparent).
        rgba: Vec<u8>,
        clip: Rect,
    },
}

/// Live SH-4 2D draw-call recorder.
#[derive(Debug, Default)]
pub struct HdDrawRecorder {
    /// Complete frame commands committed at `FlushFrame` (`0x8931_25f0`) boundaries (atomically
    /// double-buffered so live renderers never observe half-drawn menus or list rows).
    pub cmds: Vec<DrawCmd>,
    /// In-progress commands accumulated in `vapp1`'s backbuffer before the next `FlushFrame`.
    staging: Vec<DrawCmd>,
    /// True if `staging` observed a full-screen clear since the previous `FlushFrame`.
    staging_cleared: bool,
    /// Total commands observed across the entire run.
    pub total_cmds: u64,
    /// Number of `FlushFrame` (`0x8931_25f0`) boundaries observed.
    pub frames_flushed: u64,
    /// Number of full-screen clears observed since creation.
    pub full_clears: u64,
    /// Active suppression frame `(return_pc, entry_sp)` for high-level primitives.
    suppress_ret: Option<(u32, u32)>,
    /// Active `DrawIconById` `(return_pc, entry_sp, icon_id)` waiting for its nested `DrawBitmap`.
    pending_icon: Option<(u32, u32, u16)>,
}

impl HdDrawRecorder {
    /// Create an empty recorder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Active return PCs that must exit JIT chaining so nested suppression / icon tags clear on time.
    #[must_use]
    #[inline]
    pub fn pending_return_pcs(&self) -> (Option<u32>, Option<u32>) {
        (
            self.suppress_ret.map(|(pc, _)| pc),
            self.pending_icon.map(|(pc, _, _)| pc),
        )
    }

    /// Take all accumulated commands since the last call (used by incremental live renderers so
    /// command memory stays bounded across multi-hour sessions).
    pub fn take_cmds(&mut self) -> Vec<DrawCmd> {
        std::mem::take(&mut self.cmds)
    }

    /// Inspect the current SH-4 instruction boundary before `Machine::step`.
    ///
    /// Fast path: immediately returns for any PC outside the 11 hooked graphics entry points
    /// (plus checking active return-address guards when inside a hooked primitive).
    #[inline]
    pub fn observe(&mut self, cpu: &Cpu, board: &Board) {
        let pc = cpu.pc;
        if let Some((ret_pc, entry_sp)) = self.suppress_ret
            && pc == ret_pc
            && cpu.r[15].abs_diff(entry_sp) <= 0x20
        {
            self.suppress_ret = None;
        }
        if let Some((ret_pc, entry_sp, _)) = self.pending_icon
            && pc == ret_pc
            && cpu.r[15].abs_diff(entry_sp) <= 0x20
        {
            self.pending_icon = None;
        }
        // Fast reject: all hooked vapp1 graphics routines live in 0x8931_25f0..=0x8932_4660.
        if !(pc::FLUSH_FRAME..=pc::DRAW_ICON_BY_ID).contains(&pc) {
            return;
        }
        match pc {
            pc::FLUSH_FRAME
            | pc::DRAW_BITMAP
            | pc::PUT_PIXEL
            | pc::DRAW_HLINE
            | pc::DRAW_VLINE
            | pc::FRAME_RECT
            | pc::FILL_RECT
            | pc::DRAW_PANEL_FRAME
            | pc::DRAW_BEVEL_BOX
            | pc::DRAW_TEXT
            | pc::DRAW_ICON_BY_ID => self.handle_hook(pc, cpu, board),
            _ => {}
        }
    }

    #[inline(never)]
    fn handle_hook(&mut self, pc: u32, cpu: &Cpu, board: &Board) {
        let sp = cpu.r[15];
        let ret_pc = cpu.pr;

        if pc == pc::FLUSH_FRAME {
            // `FlushFrame` is strictly top-level; clearing any stray guards guarantees suppression
            // can never get stuck across frame boundaries, and committing staged commands here
            // matches Roland's double-buffered VRAM flush so live consumers never tear/flicker.
            self.suppress_ret = None;
            self.pending_icon = None;
            self.frames_flushed += 1;
            if self.staging_cleared {
                self.cmds.clear();
                self.staging_cleared = false;
            }
            if !self.staging.is_empty() {
                self.cmds.append(&mut self.staging);
                if self.cmds.len() >= 16_384 {
                    let drain_to = self.cmds.len() - 8_192;
                    self.cmds.drain(..drain_to);
                }
            }
            return;
        }

        // Ignore sub-calls made inside DrawText / Draw3DBevelBox / DrawPanelFrame / FrameRect.
        if self.suppress_ret.is_some() {
            return;
        }

        match pc {
            pc::DRAW_ICON_BY_ID => {
                let icon_id = (cpu.r[7] & 0xFFFF) as u16;
                self.pending_icon = Some((ret_pc, sp, icon_id));
            }
            pc::FILL_RECT => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let rect = read_rect(board, cpu.r[5]).normalized();
                let clip = read_canvas_clip(board, canvas);
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_color, pal_idx);

                // Only clear history if the *clipped* rectangle truly covers the full 320x240 LCD.
                let eff_x0 = rect.x0.max(clip.x0);
                let eff_y0 = rect.y0.max(clip.y0);
                let eff_x1 = rect.x1.min(clip.x1);
                let eff_y1 = rect.y1.min(clip.y1);
                if eff_x0 <= 0 && eff_y0 <= 0 && eff_x1 >= 319 && eff_y1 >= 239 {
                    self.staging.clear();
                    self.staging_cleared = true;
                    self.full_clears += 1;
                }

                self.push(DrawCmd::FillRect { rect, color, raw_color, clip });
            }
            pc::FRAME_RECT => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let rect = read_rect(board, cpu.r[5]).normalized();
                let clip = read_canvas_clip(board, canvas);
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_color, pal_idx);
                self.suppress_ret = Some((ret_pc, sp));
                self.push(DrawCmd::FrameRect { rect, color, raw_color, clip });
            }
            pc::DRAW_BEVEL_BOX => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let rect = read_rect(board, cpu.r[5]).normalized();
                let border_w = (cpu.r[6] & 0xFFFF).max(1) as u16;
                let raised = cpu.r[7] != 0;
                let raw_bg = read_u32(board, sp);
                let has_fill = (raw_bg as i32) >= 0;
                let clip = read_canvas_clip(board, canvas);
                let raw_fore = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let fore_color = resolve_color(board, raw_fore, pal_idx);
                let bg_color = resolve_raw_only(board, raw_bg, fore_color);
                self.suppress_ret = Some((ret_pc, sp));
                self.push(DrawCmd::BevelBox {
                    rect,
                    border_w,
                    raised,
                    has_fill,
                    bg_color,
                    raw_bg,
                    fore_color,
                    clip,
                });
            }
            pc::DRAW_PANEL_FRAME => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let rect = read_rect(board, cpu.r[5]).normalized();
                let border_w = (cpu.r[6] & 0xFFFF).max(1) as u16;
                let raised = cpu.r[7] != 0;
                let clip = read_canvas_clip(board, canvas);
                let raw_fore = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_fore, pal_idx);
                self.suppress_ret = Some((ret_pc, sp));
                self.push(DrawCmd::PanelFrame { rect, border_w, raised, color, clip });
            }
            pc::DRAW_HLINE => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let x1 = cpu.r[5] as i16;
                let y = cpu.r[6] as i16;
                let x2 = cpu.r[7] as i16;
                let clip = read_canvas_clip(board, canvas);
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_color, pal_idx);
                self.push(DrawCmd::HLine {
                    x1: x1.min(x2),
                    y,
                    x2: x1.max(x2),
                    color,
                    raw_color,
                    clip,
                });
            }
            pc::DRAW_VLINE => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let x = cpu.r[5] as i16;
                let y1 = cpu.r[6] as i16;
                let y2 = cpu.r[7] as i16;
                let clip = read_canvas_clip(board, canvas);
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_color, pal_idx);
                self.push(DrawCmd::VLine {
                    x,
                    y1: y1.min(y2),
                    y2: y1.max(y2),
                    color,
                    raw_color,
                    clip,
                });
            }
            pc::PUT_PIXEL => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let x = cpu.r[5] as i16;
                let y = cpu.r[6] as i16;
                let clip = read_canvas_clip(board, canvas);
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_color, pal_idx);
                self.push(DrawCmd::PutPixel { x, y, color, clip });
            }
            pc::DRAW_TEXT => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let x = cpu.r[5] as i16;
                let y = cpu.r[6] as i16;
                let str_ptr = cpu.r[7];
                let max_len = read_u32(board, sp);
                let limit = if max_len == 0 || max_len > 256 { 256 } else { max_len as usize };
                let (text, raw_bytes) = read_cstr_bytes(board, str_ptr, limit);
                let clip = read_canvas_clip(board, canvas);
                let font_id = read_u32(board, canvas.wrapping_add(0x0c));
                let text_mode = read_u32(board, canvas.wrapping_add(0x10));
                let font_ptr = read_u32(board, canvas.wrapping_add(0x14));
                let (font_w, font_h) = if font_ptr != 0 {
                    (read_u8(board, font_ptr.wrapping_add(0x0c)), read_u8(board, font_ptr.wrapping_add(0x0d)))
                } else {
                    (6, 10)
                };
                let char_widths: Vec<u16> = raw_bytes
                    .iter()
                    .map(|&b| font_glyph_width(board, font_ptr, b, u16::from(font_w.max(4))))
                    .collect();
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let color = resolve_color(board, raw_color, pal_idx);
                let raw_back = read_u32(board, canvas.wrapping_add(0x20));
                let back_pal = read_u8(board, canvas.wrapping_add(0x25));
                let back_color = resolve_color(board, raw_back, back_pal);

                self.suppress_ret = Some((ret_pc, sp));
                if !text.is_empty() {
                    self.push(DrawCmd::Text {
                        x,
                        y,
                        text,
                        char_widths,
                        font_id,
                        font_w,
                        font_h,
                        text_mode,
                        color,
                        raw_color,
                        back_color,
                        raw_back,
                        clip,
                    });
                }
            }
            pc::DRAW_BITMAP => {
                let canvas = cpu.r[4];
                if !is_screen_canvas(board, canvas) {
                    return;
                }
                let x = cpu.r[5] as i16;
                let y = cpu.r[6] as i16;
                let bmp_ptr = cpu.r[7];
                let pixels_ptr = read_u32(board, bmp_ptr);
                let w = read_u16(board, bmp_ptr.wrapping_add(0x04));
                let h = read_u16(board, bmp_ptr.wrapping_add(0x06));
                let stride = read_u16(board, bmp_ptr.wrapping_add(0x08));
                let bpp = read_u8(board, bmp_ptr.wrapping_add(0x0a));
                let clip = read_canvas_clip(board, canvas);
                let raw_color = read_u32(board, canvas.wrapping_add(0x1c));
                let pal_idx = read_u8(board, canvas.wrapping_add(0x24));
                let fore_color = resolve_color(board, raw_color, pal_idx);
                let icon_id = self.pending_icon.map(|(_, _, id)| id);

                // Suppress fallback sub-calls inside DrawBitmap (e.g. null-pixel rect fill).
                self.suppress_ret = Some((ret_pc, sp));

                if w == 0 || h == 0 || w > 320 || h > 240 {
                    return;
                }

                // Only clear history if the *clipped* bitmap covers the entire 320x240 LCD.
                let eff_x0 = x.max(clip.x0);
                let eff_y0 = y.max(clip.y0);
                let eff_x1 = (x + w as i16 - 1).min(clip.x1);
                let eff_y1 = (y + h as i16 - 1).min(clip.y1);
                if eff_x0 <= 0 && eff_y0 <= 0 && eff_x1 >= 319 && eff_y1 >= 239 {
                    self.staging.clear();
                    self.staging_cleared = true;
                    self.full_clears += 1;
                }

                let rgba = if pixels_ptr != 0 {
                    decode_bitmap_rgba(board, pixels_ptr, w, h, stride, bpp, fore_color)
                } else {
                    Vec::new()
                };

                self.push(DrawCmd::Bitmap {
                    x,
                    y,
                    w,
                    h,
                    stride,
                    bpp,
                    icon_id,
                    fore_color,
                    rgba,
                    clip,
                });
            }
            _ => {}
        }
    }

    fn push(&mut self, cmd: DrawCmd) {
        self.total_cmds += 1;
        // Bound staging buffer against pathological runs without a FlushFrame.
        if self.staging.len() >= 16_384 {
            let drain_to = self.staging.len() / 2;
            self.staging.drain(..drain_to);
        }
        self.staging.push(cmd);
    }
}

/// Check that `canvas` targets the 320×240 main LCD surface (not an offscreen scratch bitmap).
fn is_screen_canvas(board: &Board, canvas: u32) -> bool {
    let surf = read_u32(board, canvas);
    if surf == 0 {
        return false;
    }
    let w = read_u16(board, surf.wrapping_add(4));
    let h = read_u16(board, surf.wrapping_add(6));
    w == 320 && h == 240
}

fn read_rect(board: &Board, ptr: u32) -> Rect {
    Rect {
        x0: read_i16(board, ptr),
        y0: read_i16(board, ptr.wrapping_add(2)),
        x1: read_i16(board, ptr.wrapping_add(4)),
        y1: read_i16(board, ptr.wrapping_add(6)),
    }
}

fn read_canvas_clip(board: &Board, canvas: u32) -> Rect {
    read_rect(board, canvas.wrapping_add(4)).normalized()
}

/// Expand a 4-bit-in-high-nibble hardware palette component to 8 bits.
#[inline]
const fn expand_pal(b: u8) -> u8 {
    (b & 0xF0) | (b >> 4)
}

fn palette_rgb(board: &Board, idx: u8) -> [u8; 3] {
    let [r, g, b] = board.video.palette()[usize::from(idx)];
    [expand_pal(r), expand_pal(g), expand_pal(b)]
}

fn resolve_color(board: &Board, raw: u32, pal_idx: u8) -> [u8; 3] {
    if raw < 0x0100_0000 {
        [((raw >> 16) & 0xFF) as u8, ((raw >> 8) & 0xFF) as u8, (raw & 0xFF) as u8]
    } else {
        palette_rgb(board, pal_idx)
    }
}

fn resolve_raw_only(board: &Board, raw: u32, fallback: [u8; 3]) -> [u8; 3] {
    if raw < 0x0100_0000 {
        [((raw >> 16) & 0xFF) as u8, ((raw >> 8) & 0xFF) as u8, (raw & 0xFF) as u8]
    } else {
        match raw {
            0x0100_0000 => [255, 255, 255],
            0x0100_0001 => [0, 0, 0],
            0x0100_0002 => [0x55, 0x55, 0x55],
            0x0100_0003 => [0xBB, 0xBB, 0xBB],
            _ => {
                let _ = board;
                fallback
            }
        }
    }
}

/// Decode a `vapp1` bitmap (`bpp = 1, 2, 8, 0x20`) into `w * h * 4` RGBA bytes.
fn decode_bitmap_rgba(
    board: &Board,
    pixels_ptr: u32,
    w: u16,
    h: u16,
    stride: u16,
    bpp: u8,
    fore_color: [u8; 3],
) -> Vec<u8> {
    let width = usize::from(w);
    let height = usize::from(h);
    let mut out = vec![0u8; width * height * 4];
    let chroma_rgb = palette_rgb(board, CHROMA_KEY_INDEX);

    match bpp {
        1 => {
            let row_bytes = usize::from(stride).max(width.div_ceil(8));
            for y in 0..height {
                let row_addr = pixels_ptr.wrapping_add((y * row_bytes) as u32);
                for x in 0..width {
                    let byte = read_u8(board, row_addr.wrapping_add((x >> 3) as u32));
                    if (byte & (0x80 >> (x & 7))) != 0 {
                        let dst = (y * width + x) * 4;
                        out[dst] = fore_color[0];
                        out[dst + 1] = fore_color[1];
                        out[dst + 2] = fore_color[2];
                        out[dst + 3] = 255;
                    }
                }
            }
        }
        2 => {
            let row_bytes = usize::from(stride).max(width.div_ceil(4));
            for y in 0..height {
                let row_addr = pixels_ptr.wrapping_add((y * row_bytes) as u32);
                for x in 0..width {
                    let byte = read_u8(board, row_addr.wrapping_add((x >> 2) as u32));
                    let shift = 6 - ((x & 3) * 2);
                    let shade = (byte >> shift) & 3;
                    let v = match shade {
                        0 => 0u8,
                        1 => 85,
                        2 => 170,
                        _ => 255,
                    };
                    let dst = (y * width + x) * 4;
                    out[dst] = v;
                    out[dst + 1] = v;
                    out[dst + 2] = v;
                    out[dst + 3] = 255;
                }
            }
        }
        8 => {
            let row_bytes = usize::from(stride).max(width);
            for y in 0..height {
                let row_addr = pixels_ptr.wrapping_add((y * row_bytes) as u32);
                for x in 0..width {
                    let idx = read_u8(board, row_addr.wrapping_add(x as u32));
                    if idx == CHROMA_KEY_INDEX {
                        continue;
                    }
                    let [r, g, b] = palette_rgb(board, idx);
                    let dst = (y * width + x) * 4;
                    out[dst] = r;
                    out[dst + 1] = g;
                    out[dst + 2] = b;
                    out[dst + 3] = 255;
                }
            }
        }
        0x20 => {
            // `stride` in vapp1 32bpp bitmaps is bytes per row (4 * w), or pixels if < 4*w.
            let row_bytes = if usize::from(stride) >= width * 4 {
                usize::from(stride)
            } else {
                width * 4
            };
            for y in 0..height {
                let row_addr = pixels_ptr.wrapping_add((y * row_bytes) as u32);
                for x in 0..width {
                    let p = row_addr.wrapping_add((x * 4) as u32);
                    let b = read_u8(board, p);
                    let g = read_u8(board, p.wrapping_add(1));
                    let r = read_u8(board, p.wrapping_add(2));
                    // Quantize to 4-bit to test exact chroma-key match (0x7c).
                    if expand_pal(r) == chroma_rgb[0]
                        && expand_pal(g) == chroma_rgb[1]
                        && expand_pal(b) == chroma_rgb[2]
                    {
                        continue;
                    }
                    let dst = (y * width + x) * 4;
                    out[dst] = r;
                    out[dst + 1] = g;
                    out[dst + 2] = b;
                    out[dst + 3] = 255;
                }
            }
        }
        _ => {}
    }
    out
}

/// Pure read-only byte load from SH-4 physical RAM/flash (P1/P2/P0 addresses).
#[inline]
fn read_u8(board: &Board, vaddr: u32) -> u8 {
    let phys = vaddr & 0x1FFF_FFFF;
    if (0x0800_0000..0x0C00_0000).contains(&phys) {
        let off = (phys - 0x0800_0000) as usize;
        board.xt_ram.get(off).copied().unwrap_or(0)
    } else if (0x0C00_0000..0x1000_0000).contains(&phys) {
        let off = (phys - 0x0C00_0000) as usize;
        board.sdram.get(off).copied().unwrap_or(0)
    } else if phys < 0x0400_0000 {
        let flash = board.flash.contents();
        if flash.is_empty() {
            0
        } else {
            flash[(phys as usize) & (flash.len() - 1)]
        }
    } else {
        0
    }
}

#[inline]
fn read_u16(board: &Board, vaddr: u32) -> u16 {
    u16::from_le_bytes([read_u8(board, vaddr), read_u8(board, vaddr.wrapping_add(1))])
}

#[inline]
fn read_i16(board: &Board, vaddr: u32) -> i16 {
    i16::from_le_bytes([read_u8(board, vaddr), read_u8(board, vaddr.wrapping_add(1))])
}

#[inline]
fn read_u32(board: &Board, vaddr: u32) -> u32 {
    u32::from_le_bytes([
        read_u8(board, vaddr),
        read_u8(board, vaddr.wrapping_add(1)),
        read_u8(board, vaddr.wrapping_add(2)),
        read_u8(board, vaddr.wrapping_add(3)),
    ])
}

/// Look up the exact pixel advance width of byte `ch` in a `vapp1` font struct (`0x8932_a280`).
fn font_glyph_width(board: &Board, font_ptr: u32, ch: u8, fallback_w: u16) -> u16 {
    if font_ptr == 0 || ch == b'\n' || ch == b'\r' {
        return 0;
    }
    let table_ptr = read_u32(board, font_ptr.wrapping_add(0x10));
    if table_ptr == 0 {
        return fallback_w;
    }
    let first = read_u16(board, font_ptr.wrapping_add(0x06));
    let last = read_u16(board, font_ptr.wrapping_add(0x08));
    let def_ch = read_u16(board, font_ptr.wrapping_add(0x0a));
    let mut code = u16::from(ch);
    if code < first || code > last {
        if (b'a'..=b'z').contains(&ch) {
            let up = u16::from(ch - 0x20);
            code = if up >= first && up <= last { up } else { def_ch };
        } else {
            code = def_ch;
        }
    }
    if code < first || code > last {
        return fallback_w;
    }
    let entry = table_ptr.wrapping_add(u32::from(code - first) * 12);
    let w = read_u16(board, entry.wrapping_add(4));
    if w == 0 || w > 64 { fallback_w } else { w }
}

fn read_cstr_bytes(board: &Board, ptr: u32, limit: usize) -> (String, Vec<u8>) {
    let mut out = String::new();
    let mut raw = Vec::new();
    for i in 0..limit {
        let b = read_u8(board, ptr.wrapping_add(i as u32));
        if b == 0 {
            break;
        }
        if b == b'\r' {
            continue;
        }
        raw.push(b);
        if (0x20..=0x7E).contains(&b) || b == b'\n' {
            out.push(b as char);
        } else {
            // Preserve Roland custom glyph codes (e.g. quarter-note tempo icon) in PUA range.
            out.push(char::from_u32(0xE000 + u32::from(b)).unwrap_or(' '));
        }
    }
    (out, raw)
}
