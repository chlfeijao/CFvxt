//! 4× HD (`1280×960`) antialiased SDF + `ab_glyph` vector renderer for intercepted SH-4 OS draw
//! calls (`machine::hd_gfx::DrawCmd`).
//!
//! Styled to match the exact `01 // HD V-SYNTH` color schema (`design/styles.css`):
//! - Canvas Void `#0B0D11`, Top Bar `#0E1117`, Telemetry Bar `#0A0C10`, Hero Bar `#0D1016`
//! - Module Card `#12151B` (`rgba(18,21,27,0.92)`), Module Header `#1C2029`, Elevated `#171B22`
//! - Hairline `#282D38`, Bright Hairline `#3A4150`
//! - Tabs: Inactive `#12151D` (`#9EA4B0` ink), Active `#1E2536` + `#2B66FF` top bar, Exit `#0E221D` (`#00E5A3` ink)
//! - Accents: Field Cobalt `#2B66FF`, Phosphor Mint `#00E5A3`, VariPhrase Amber `#FFB020`,
//!   Signal Red `#FF4422`, Cyan `#38BDF8`, Bone Ink `#ECEAE2`, Secondary Ink `#9EA4B0`
//! - Every box, tab, label, value, routing line, rotary knob, fader, and icon comes directly
//!   from the live emulated SH-4 CPU executing Roland's `vapp1` graphics calls.

#![allow(
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::too_many_arguments,
    reason = "2D pixel rasterizer coordinate math"
)]

use std::collections::HashMap;
use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use machine::hd_gfx::{DrawCmd, Rect};

/// Logical LCD dimensions.
pub const LCD_W: usize = 320;
pub const LCD_H: usize = 240;
/// Upscale factor (`4×` => `1280×960` native HD vector output).
pub const SCALE: usize = 4;
pub const HD_W: usize = LCD_W * SCALE;
pub const HD_H: usize = LCD_H * SCALE;

const FULL_CLIP: Rect = Rect { x0: 0, y0: 0, x1: 319, y1: 239 };

static FONT_BOLD_BYTES: &[u8] = include_bytes!("../../plugin/assets/fonts/RobotoCondensed-Bold.ttf");
static FONT_REG_BYTES: &[u8] = include_bytes!("../../plugin/assets/fonts/RobotoCondensed-Regular.ttf");
static FONT_MONO_BYTES: &[u8] = include_bytes!("../../plugin/assets/fonts/JetBrainsMono-Medium.ttf");

// Exact `01 // HD V-SYNTH` palette tokens from `design/styles.css`.
const C_VOID: [f32; 3] = [11.0, 13.0, 17.0]; // #0B0D11 (--lcd-bg)
const C_WELL_DARK: [f32; 3] = [7.0, 9.0, 12.0]; // #07090C (tracks, scopes, wells)
const C_DIAL_WELL: [f32; 3] = [9.0, 11.0, 15.0]; // #090B0F
const C_TOP_BAR: [f32; 3] = [14.0, 17.0, 23.0]; // #0E1117
const C_TELEMETRY_BAR: [f32; 3] = [10.0, 12.0, 16.0]; // #0A0C10
const C_HERO_BAR: [f32; 3] = [13.0, 16.0, 22.0]; // #0D1016
const C_MOD_BG: [f32; 3] = [18.0, 21.0, 27.0]; // #12151B (--mod-bg)
const C_MOD_HEADER: [f32; 3] = [28.0, 32.0, 41.0]; // #1C2029 (--mod-header-bg)
const C_ELEVATED: [f32; 3] = [21.0, 25.0, 34.0]; // #151922
const C_TAB_INACTIVE: [f32; 3] = [18.0, 21.0, 29.0]; // #12151D
const C_TAB_ACTIVE: [f32; 3] = [30.0, 37.0, 54.0]; // #1E2536
const C_TAB_EXIT: [f32; 3] = [14.0, 34.0, 29.0]; // rgba(0,229,163,0.10) over #0C0E13
const C_HAIRLINE: [f32; 3] = [40.0, 45.0, 56.0]; // #282D38 (--hairline)
const C_HAIRLINE_HI: [f32; 3] = [58.0, 65.0, 80.0]; // #3A4150 (--hairline-bright)
const C_DIAL_TRACK: [f32; 3] = [36.0, 41.0, 52.0]; // #242934

const C_COBALT: [f32; 3] = [43.0, 102.0, 255.0]; // #2B66FF (--field-cobalt)
const C_MINT: [f32; 3] = [0.0, 229.0, 163.0]; // #00E5A3 (--field-mint)
const C_AMBER: [f32; 3] = [255.0, 176.0, 32.0]; // #FFB020 (--field-amber)
const C_RED: [f32; 3] = [255.0, 68.0, 34.0]; // #FF4422 (--field-red)
const C_CYAN: [f32; 3] = [56.0, 189.0, 248.0]; // #38BDF8 (--field-cyan)

const C_INK_BONE: [f32; 3] = [236.0, 234.0, 226.0]; // #ECEAE2 (--ink-primary)
const C_INK_WHITE: [f32; 3] = [250.0, 250.0, 248.0]; // #FAFAF8
const C_INK_SECONDARY: [f32; 3] = [158.0, 164.0, 176.0]; // #9EA4B0 (--ink-secondary)
const C_INK_MUTED: [f32; 3] = [94.0, 100.0, 114.0]; // #5E6472 (--ink-muted)

struct Fonts {
    bold: FontRef<'static>,
    reg: FontRef<'static>,
    mono: FontRef<'static>,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| Fonts {
        bold: FontRef::try_from_slice(FONT_BOLD_BYTES).expect("valid RobotoCondensed-Bold.ttf"),
        reg: FontRef::try_from_slice(FONT_REG_BYTES).expect("valid RobotoCondensed-Regular.ttf"),
        mono: FontRef::try_from_slice(FONT_MONO_BYTES).expect("valid JetBrainsMono-Medium.ttf"),
    })
}

/// Precomputed `1280×960×3` Obsidian studio backdrop (computed once per process so screen clears
/// are a ~0.15 ms `memcpy` instead of 1.2M `exp()` + 4.9M `sin()` evaluations).
fn obsidian_backdrop() -> &'static [u8] {
    static BACKDROP: OnceLock<Vec<u8>> = OnceLock::new();
    BACKDROP.get_or_init(|| {
        let mut rgb = vec![0u8; HD_W * HD_H * 3];
        let wf = HD_W as f32;
        let hf = HD_H as f32;
        // Precompute x-dependent horizon wave curves once per column (1280 entries instead of 1.23M).
        let mut wave_y1 = vec![0.0f32; HD_W];
        let mut wave_y2 = vec![0.0f32; HD_W];
        let mut wave_y3 = vec![0.0f32; HD_W];
        let mut dx1_sq = vec![0.0f32; HD_W];
        for px in 0..HD_W {
            let nx = px as f32 / wf;
            let dx1 = nx - 0.50;
            dx1_sq[px] = dx1 * dx1 * 4.0;
            let env = ((nx - 0.03).clamp(0.0, 1.0) * std::f32::consts::PI).sin();
            wave_y1[px] = 0.55 + 0.09 * (nx * std::f32::consts::TAU * 1.5 + 0.4).sin() * env;
            wave_y2[px] = 0.59 + 0.065 * (nx * std::f32::consts::TAU * 2.2 + 1.5).sin() * env;
            wave_y3[px] = 0.51 + 0.05 * (nx * std::f32::consts::TAU * 3.0 + 2.5).sin() * env;
        }
        for py in 0..HD_H {
            let ny = py as f32 / hf;
            let dy1 = ny - 0.52;
            let dy1_sq = dy1 * dy1 * 5.0;
            let in_waves = ny > 0.25 && ny < 0.89;
            let grid_y = py % 32 == 0;
            let row = py * HD_W * 3;
            for px in 0..HD_W {
                let g1 = (-(dx1_sq[px] + dy1_sq)).exp() * 0.08;
                let mut r = C_VOID[0] + g1 * C_COBALT[0];
                let mut g = C_VOID[1] + g1 * C_COBALT[1];
                let mut b = C_VOID[2] + g1 * C_COBALT[2];

                if grid_y || px % 32 == 0 {
                    r += 4.5;
                    g += 5.0;
                    b += 6.0;
                }

                if in_waves {
                    let d1 = ((ny - wave_y1[px]) * hf).abs();
                    let d2 = ((ny - wave_y2[px]) * hf).abs();
                    let d3 = ((ny - wave_y3[px]) * hf).abs();
                    if d1 < 2.0 {
                        let a = (1.0 - d1 / 2.0) * 0.17;
                        r = lerp(r, C_COBALT[0], a);
                        g = lerp(g, C_COBALT[1], a);
                        b = lerp(b, C_COBALT[2], a);
                    }
                    if d2 < 1.8 {
                        let a = (1.0 - d2 / 1.8) * 0.14;
                        r = lerp(r, C_MINT[0], a);
                        g = lerp(g, C_MINT[1], a);
                        b = lerp(b, C_MINT[2], a);
                    }
                    if d3 < 1.5 {
                        let a = (1.0 - d3 / 1.5) * 0.09;
                        r = lerp(r, C_AMBER[0], a);
                        g = lerp(g, C_AMBER[1], a);
                        b = lerp(b, C_AMBER[2], a);
                    }
                }

                let idx = row + px * 3;
                rgb[idx] = clamp_u8(r);
                rgb[idx + 1] = clamp_u8(g);
                rgb[idx + 2] = clamp_u8(b);
            }
        }
        rgb
    })
}

/// 4× HD RGB framebuffer with SDF antialiased drawing primitives.
pub struct HdCanvas {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
    /// Logical `(x, y)` coordinates of Signal Red encoder badges (`[1]`..`[8]`) in the active frame,
    /// used to style encoder-assigned rotary knobs with Signal Red `#FF4422` arcs.
    encoder_badges: Vec<(i16, i16)>,
    /// True when the active OS screen is `PATCH PLAY` (enables color-coded signal routing pipes).
    is_patch_play: bool,
    /// Button-sized raw fills recorded in draw order so icon tiles inherit their true active/selected
    /// state and fixed outer button bounds from the OS's preceding `FillRect`/`BevelBox`.
    recent_fills: Vec<(Rect, [u8; 3])>,
    /// Exclusive pixel dirty bounds `[x0, y0, x1, y1]` modified since the last `take_dirty()`.
    dirty: Option<[usize; 4]>,
}

impl Default for HdCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl HdCanvas {
    /// Allocate a `1280×960` canvas pre-filled with the `#0B0D11` HD V-Synth backdrop.
    #[must_use]
    pub fn new() -> Self {
        let mut c = Self {
            w: HD_W,
            h: HD_H,
            rgb: obsidian_backdrop().to_vec(),
            encoder_badges: Vec::new(),
            is_patch_play: false,
            recent_fills: Vec::new(),
            dirty: Some([0, 0, HD_W, HD_H]),
        };
        c.dirty = Some([0, 0, HD_W, HD_H]);
        c
    }

    #[inline]
    fn mark_dirty(&mut self, x0: usize, y0: usize, x1: usize, y1: usize) {
        let x0 = x0.min(self.w);
        let y0 = y0.min(self.h);
        let x1 = x1.min(self.w);
        let y1 = y1.min(self.h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        self.dirty = Some(match self.dirty {
            Some([ax0, ay0, ax1, ay1]) => [ax0.min(x0), ay0.min(y0), ax1.max(x1), ay1.max(y1)],
            None => [x0, y0, x1, y1],
        });
    }

    /// Take the tight pixel dirty bounds `[x0, y0, x1, y1]` modified since the previous call.
    pub fn take_dirty(&mut self) -> Option<[usize; 4]> {
        self.dirty.take()
    }

    /// Render a full list of intercepted SH-4 OS draw commands.
    pub fn render_commands(&mut self, cmds: &[DrawCmd]) {
        // Pre-scan live red encoder badges (`[1]`..`[8]`) and top-bar page title, resetting on
        // full-body page transitions so stale badges from a previous screen never bleed through.
        self.encoder_badges.clear();
        self.recent_fills.clear();
        self.is_patch_play = false;
        for cmd in cmds {
            match cmd {
                DrawCmd::BevelBox { rect, .. } | DrawCmd::FillRect { rect, .. }
                    if rect.width() >= 318 && rect.height() >= 195 =>
                {
                    self.encoder_badges.clear();
                }
                DrawCmd::Bitmap { w, h, .. } if *w >= 280 && *h >= 160 => {
                    self.encoder_badges.clear();
                }
                DrawCmd::Text { x, y, text, raw_back, back_color, .. } => {
                    if *y <= 6 && *x <= 10 {
                        self.is_patch_play = text.contains("PATCH PLAY");
                    }
                    if (*raw_back as i32) >= 0 && is_red_hue(*back_color) {
                        self.encoder_badges.push((*x, *y));
                    }
                }
                _ => {}
            }
        }
        for cmd in cmds {
            self.render_cmd(cmd);
        }
    }

    /// Locate the most recent OS button fill enclosing an icon bitmap, returning the expanded
    /// outer button rectangle (absorbing its legacy 3D bevel lines) and whether the OS painted
    /// its active/selected pale-mint fill.
    fn find_enclosing_button(&self, x: i16, y: i16, w: u16, h: u16) -> Option<(Rect, bool)> {
        let wi = i32::from(w);
        let hi = i32::from(h);
        let rx1 = x + w as i16 - 1;
        let ry1 = y + h as i16 - 1;
        for &(r, col) in self.recent_fills.iter().rev() {
            if r.x0 <= x
                && r.y0 <= y
                && r.x1 >= rx1
                && r.y1 >= ry1
                && r.width() <= wi + 12
                && r.height() <= hi + 12
            {
                let selected = is_mint_hue(col) && lum(col) > 145.0;
                let pad_x = if r.width() <= wi + 4 { 2 } else { 1 };
                let pad_y = if r.height() <= hi + 4 { 2 } else { 1 };
                let outer = Rect {
                    x0: r.x0 - pad_x,
                    y0: r.y0 - pad_y,
                    x1: r.x1 + pad_x,
                    y1: r.y1 + pad_y,
                };
                return Some((outer, selected));
            }
        }
        None
    }

    fn has_nearby_encoder_badge(&self, x: i16, y: i16) -> bool {
        // Roland draws encoder badges [1]..[8] immediately to the top-left of their assigned knob.
        self.encoder_badges.iter().any(|&(bx, by)| {
            let dx = i32::from(bx) - i32::from(x);
            let dy = i32::from(by) - i32::from(y);
            (-16..=6).contains(&dx) && (-8..=8).contains(&dy)
        })
    }

    fn render_cmd(&mut self, cmd: &DrawCmd) {
        match cmd {
            DrawCmd::FillRect { rect, color, clip, .. } => self.render_fill_rect(*rect, *color, *clip),
            DrawCmd::FrameRect { rect, color, clip, .. } => self.render_frame_rect(*rect, *color, *clip),
            DrawCmd::BevelBox { rect, raised, has_fill, bg_color, fore_color, clip, .. } => {
                self.render_bevel_box(*rect, *raised, *has_fill, *bg_color, *fore_color, *clip);
            }
            DrawCmd::PanelFrame { rect, raised, color, clip, .. } => {
                self.render_bevel_box(*rect, *raised, false, *color, *color, *clip);
            }
            DrawCmd::HLine { x1, y, x2, color, clip, .. } => self.render_hline(*x1, *y, *x2, *color, *clip),
            DrawCmd::VLine { x, y1, y2, color, clip, .. } => self.render_vline(*x, *y1, *y2, *color, *clip),
            DrawCmd::PutPixel { x, y, color, clip } => self.render_pixel(*x, *y, *color, *clip),
            DrawCmd::Text {
                x,
                y,
                text,
                char_widths,
                font_id,
                font_w,
                font_h,
                color,
                back_color,
                raw_back,
                clip,
                ..
            } => {
                self.render_text(
                    *x,
                    *y,
                    text,
                    char_widths,
                    *font_id,
                    *font_w,
                    *font_h,
                    *color,
                    *back_color,
                    *raw_back,
                    *clip,
                );
            }
            DrawCmd::Bitmap { x, y, w, h, icon_id, rgba, clip, .. } => {
                self.render_bitmap(*x, *y, *w, *h, *icon_id, rgba, *clip);
            }
        }
    }

    /// Exact `01 // HD V-SYNTH` backdrop: fast `memcpy` from precomputed static `1280×960` buffer.
    fn draw_obsidian_backdrop(&mut self, clip: Rect) {
        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32) as usize;
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32) as usize;
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32) as usize;
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32) as usize;
        let x1 = clip_x1.min(self.w);
        let y1 = clip_y1.min(self.h);
        if x1 <= clip_x0 || y1 <= clip_y0 {
            return;
        }
        self.mark_dirty(clip_x0, clip_y0, x1, y1);
        let src = obsidian_backdrop();
        if clip_x0 == 0 && x1 == self.w {
            let start = clip_y0 * self.w * 3;
            let end = y1 * self.w * 3;
            self.rgb[start..end].copy_from_slice(&src[start..end]);
        } else {
            let row_bytes = (x1 - clip_x0) * 3;
            for py in clip_y0..y1 {
                let off = (py * self.w + clip_x0) * 3;
                self.rgb[off..off + row_bytes].copy_from_slice(&src[off..off + row_bytes]);
            }
        }
    }

    fn render_fill_rect(&mut self, rect: Rect, color: [u8; 3], clip: Rect) {
        let w = rect.width();
        let h = rect.height();
        if w <= 0 || h <= 0 {
            return;
        }
        if (16..=80).contains(&w) && (14..=60).contains(&h) {
            self.recent_fills.push((rect, color));
        }
        if rect.x0 <= 0 && rect.y0 <= 0 && w >= 318 && h >= 210 {
            self.draw_obsidian_backdrop(clip);
            return;
        }
        let s = SCALE as f32;
        let x0 = f32::from(rect.x0) * s;
        let y0 = f32::from(rect.y0) * s;
        let x1 = f32::from(rect.x1 + 1) * s;
        let y1 = f32::from(rect.y1 + 1) * s;

        // Bottom 9-tab background strip `(0,215)..(319,239)` -> `#0C0E13` + `#3A4150` top hairline.
        if rect.y0 >= 213 && w >= 300 {
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, [12.0, 14.0, 19.0], 1.0, clip);
            self.fill_rounded_rect(x0, y0, x1, y0 + 2.0, 0.0, C_HAIRLINE_HI, 1.0, clip);
            return;
        }

        // Hero patch banner interior `(86,32)..(312,55)` -> `#0D1016` with subtle left-to-right wash.
        if (28..=36).contains(&rect.y0) && w >= 180 && h <= 30 {
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, C_HERO_BAR, 1.0, clip);
            return;
        }

        // Module header bar (`#006655`, h=8..15): exact `01 // HD V-SYNTH` `#1C2029` + `#282D38` bottom hairline
        // + crisp 6px color-coded square indicator dot on left!
        if is_dark_teal_header(color) && (8..=15).contains(&h) && (24..=100).contains(&w) {
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, C_MOD_HEADER, 1.0, clip);
            self.fill_rounded_rect(x0, y1 - 1.5, x1, y1, 0.0, C_HAIRLINE, 1.0, clip);
            // Color-coded module indicator dot matching `design/styles.css` (.mod-id-dot):
            // Left column top (OSC1) -> Amber, Left column bottom (OSC2) -> Cobalt,
            // Middle/Right (COSM/FX) -> Mint, TVA -> Bone White!
            let dot_col = if rect.x0 < 80 {
                if rect.y0 < 120 { C_AMBER } else { C_COBALT }
            } else if rect.x0 > 190 && rect.x0 < 260 {
                C_INK_BONE
            } else {
                C_MINT
            };
            let dy = (y0 + y1) * 0.5;
            self.fill_rounded_rect(x0 + 5.0, dy - 3.5, x0 + 12.0, dy + 3.5, 0.0, dot_col, 0.96, clip);
            return;
        }

        // Telemetry NUMERIC box (`y0 = 17..27`, dark fill): `#050608` recessed box with `#3A4150` border.
        if (15..=25).contains(&rect.y0) && h <= 14 && w >= 50 && lum(color) < 40.0 {
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, [5.0, 6.0, 8.0], 1.0, clip);
            self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 0.0, 1.4, C_HAIRLINE_HI, 0.95, clip);
            return;
        }

        // Universal active/selected selector button tile (`#bbffbb` / `#ccffdd` pale-mint fill):
        // renders consistently as a crisp Phosphor Mint active tile across EVERY OS page
        // (`MIX`, `TVF`, `LPF`, `-24dB/oct`, `PCM`, `LEGATO`, etc.).
        if is_active_mint_tile(color) && (24..=80).contains(&w) && (16..=65).contains(&h) && rect.y0 >= 26 && rect.y1 <= 212 {
            self.fill_rounded_rect(x0, y0, x1, y1, 2.0, [16.0, 30.0, 30.0], 1.0, clip);
            self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 4.5, 0.0, C_MINT, 1.0, clip);
            self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 2.0, 1.8, C_MINT, 0.95, clip);
            return;
        }

        // Selected light-blue bank/option button (`#99bbff`, e.g. `PATCH List` `001--016` / `241--256`):
        if is_cobalt_hue(color)
            && lum(color) > 145.0
            && (18..=90).contains(&w)
            && (14..=36).contains(&h)
            && rect.y0 >= 24
            && rect.y1 <= 212
        {
            self.fill_rounded_rect(x0, y0, x1, y1, 2.0, C_TAB_ACTIVE, 1.0, clip);
            self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 4.5, 0.0, C_COBALT, 1.0, clip);
            self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 2.0, 1.8, C_COBALT, 0.96, clip);
            return;
        }

        let mapped = map_surface_color(color, w, h, rect.y0);
        let radius = if w <= 10 || h <= 6 || w >= 280 { 0.0 } else { 2.0 };
        self.fill_rounded_rect(x0, y0, x1, y1, radius, mapped, 1.0, clip);

        if w >= 280 && rect.y0 <= 2 && h <= 16 {
            self.fill_rounded_rect(x0, y1 - 1.5, x1, y1, 0.0, C_HAIRLINE, 1.0, clip);
        }
    }

    fn render_frame_rect(&mut self, rect: Rect, color: [u8; 3], clip: Rect) {
        let w = rect.width();
        let h = rect.height();
        if w <= 0 || h <= 0 {
            return;
        }
        let s = SCALE as f32;
        let x0 = f32::from(rect.x0) * s;
        let y0 = f32::from(rect.y0) * s;
        let x1 = f32::from(rect.x1 + 1) * s;
        let y1 = f32::from(rect.y1 + 1) * s;
        let stroke = map_border_color(color);
        self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 1.0, 1.4, stroke, 0.92, clip);
    }

    fn render_bevel_box(
        &mut self,
        rect: Rect,
        raised: bool,
        has_fill: bool,
        bg_color: [u8; 3],
        fore_color: [u8; 3],
        clip: Rect,
    ) {
        let w = rect.width();
        let h = rect.height();
        if w <= 1 || h <= 1 {
            return;
        }
        let s = SCALE as f32;
        let x0 = f32::from(rect.x0) * s;
        let y0 = f32::from(rect.y0) * s;
        let x1 = f32::from(rect.x1 + 1) * s;
        let y1 = f32::from(rect.y1 + 1) * s;

        // 1. Top system bar left block (`PATCH PLAY` / `PATCH Edit ...`, y0 <= 2, x0 == 0):
        // Exact `01 // HD V-SYNTH`: `#0E1117` with soft Cobalt left-to-right gradient wash + `#2B66FF` indicator square!
        if rect.y0 <= 2 && rect.x0 <= 2 && h <= 16 && w >= 120 {
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, C_TOP_BAR, 1.0, clip);
            // Soft Cobalt gradient wash `rgba(43, 102, 255, 0.24) -> 0`
            let grad_w = (x1 - x0) * 0.72;
            let px0 = x0.max(0.0) as usize;
            let px1 = (x0 + grad_w).min(self.w as f32) as usize;
            let py0 = y0.max(0.0) as usize;
            let py1 = y1.min(self.h as f32) as usize;
            for py in py0..py1 {
                for px in px0..px1 {
                    let t = 1.0 - (px as f32 - x0) / grad_w.max(1.0);
                    self.blend_px(px, py, C_COBALT, t * 0.24);
                }
            }
            // Right & bottom `#282D38` hairline
            self.fill_rounded_rect(x1 - 1.5, y0, x1, y1, 0.0, C_HAIRLINE, 1.0, clip);
            self.fill_rounded_rect(x0, y1 - 1.5, x1, y1, 0.0, C_HAIRLINE, 1.0, clip);
            return;
        }

        // 2. Top system bar right block (patch name and number, y0 <= 2, x0 >= 140):
        if rect.y0 <= 2 && rect.x0 >= 140 && h <= 16 {
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, C_TOP_BAR, 1.0, clip);
            self.fill_rounded_rect(x0, y1 - 1.5, x1, y1, 0.0, C_HAIRLINE, 1.0, clip);
            return;
        }

        // 3. Bottom 9-tab navigation bar buttons (`y0 >= 214`):
        // Exact `01 // HD V-SYNTH`:
        // - Inactive tabs: `#12151D` with `#282D38` hairline border (NOT solid blue!)
        // - Active tab (bright cobalt `#99bbff` / `lum > 145`): `#1E2536` + crisp 3px `#2B66FF` top Cobalt bar!
        // - Exit tab (dark teal `#006655`): `#0E221D` (`rgba(0,229,163,0.10)`) + subtle Mint top hairline!
        if rect.y0 >= 214 && h >= 16 {
            let is_exit = is_mint_hue(bg_color) && !is_cobalt_hue(bg_color);
            let is_active = is_cobalt_hue(bg_color) && lum(bg_color) > 145.0;
            let fill = if is_exit {
                C_TAB_EXIT
            } else if is_active {
                C_TAB_ACTIVE
            } else {
                C_TAB_INACTIVE
            };
            self.fill_rounded_rect(x0, y0, x1, y1, 0.0, fill, 1.0, clip);
            self.stroke_rounded_rect(x0 + 0.5, y0 + 0.5, x1 - 0.5, y1 - 0.5, 0.0, 1.2, C_HAIRLINE, 0.95, clip);
            if is_active {
                self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 5.0, 0.0, C_COBALT, 1.0, clip);
            } else if is_exit {
                self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 3.5, 0.0, C_MINT, 0.55, clip);
            }
            return;
        }

        // 4. Category button (`VOX CHOIR`, around `x=44..80, y=32..56`): dark `#151922` with Mint top wash & border!
        if self.is_patch_play
            && (42..=48).contains(&rect.x0)
            && (30..=36).contains(&rect.y0)
            && (30..=42).contains(&w)
            && (18..=28).contains(&h)
        {
            self.fill_rounded_rect(x0, y0, x1, y1, 1.5, C_ELEVATED, 1.0, clip);
            self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + (y1 - y0) * 0.45, 0.0, C_MINT, 0.11, clip);
            self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 1.5, 1.5, C_MINT, 0.48, clip);
            return;
        }

        // 5. Full-body outer chassis box `(0,14)..(319,214)`:
        if w >= 318 && h >= 195 {
            if has_fill {
                // Telemetry strip (`y=14..29`) + Hero strip (`y=29..60`) + Void body (`y=60..214`)
                self.fill_rounded_rect(x0, y0, x1, 30.0 * s, 0.0, C_TELEMETRY_BAR, 1.0, clip);
                self.fill_rounded_rect(x0, 30.0 * s, x1, 60.0 * s, 0.0, C_HERO_BAR, 1.0, clip);
                self.fill_rounded_rect(x0, 60.0 * s, x1, y1, 0.0, C_VOID, 1.0, clip);
                self.fill_rounded_rect(x0, 29.5 * s, x1, 30.0 * s, 0.0, C_HAIRLINE, 1.0, clip);
                self.fill_rounded_rect(x0, 59.5 * s, x1, 60.0 * s, 0.0, C_HAIRLINE, 1.0, clip);
            } else {
                // Full-body edit page (e.g. OSC1 Edit): fresh Obsidian backdrop
                self.draw_obsidian_backdrop(rect);
            }
            return;
        }

        // 6. Architectural module cards, edit panels, & sidebar tabs (`01 // HD V-SYNTH` sharp 1.5px CAD geometry).
        let radius = if w >= 280 { 0.0 } else { 2.0 };
        if has_fill {
            if (16..=80).contains(&w) && (14..=60).contains(&h) {
                self.recent_fills.push((rect, bg_color));
            }
            if is_active_mint_tile(bg_color)
                && (24..=80).contains(&w)
                && (16..=65).contains(&h)
                && rect.y0 >= 26
                && rect.y1 <= 212
            {
                self.fill_rounded_rect(x0, y0, x1, y1, 2.0, [16.0, 30.0, 30.0], 1.0, clip);
                self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 4.5, 0.0, C_MINT, 1.0, clip);
                self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 2.0, 1.8, C_MINT, 0.95, clip);
                return;
            }
            // Selected light-blue bank/option button (e.g. `PATCH List` `001--016` / `241--256`):
            if is_cobalt_hue(bg_color)
                && lum(bg_color) > 145.0
                && (18..=90).contains(&w)
                && (14..=36).contains(&h)
                && rect.y0 >= 24
                && rect.y1 <= 212
            {
                self.fill_rounded_rect(x0, y0, x1, y1, 2.0, C_TAB_ACTIVE, 1.0, clip);
                self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 4.5, 0.0, C_COBALT, 1.0, clip);
                self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 2.0, 1.8, C_COBALT, 0.96, clip);
                return;
            }
            let fill = map_surface_color(bg_color, w, h, rect.y0);
            if raised && (30..=160).contains(&w) && h >= 30 && rect.y0 >= 55 && rect.y1 <= 212 {
                self.fill_rounded_rect(x0 + 2.0, y0 + 5.0, x1 + 2.0, y1 + 7.0, radius, [0.0, 0.0, 0.0], 0.48, clip);
            }
            self.fill_rounded_rect(x0, y0, x1, y1, radius, fill, 0.94, clip);
        }

        let src = if has_fill { bg_color } else { fore_color };
        let border_col = if raised {
            if is_red_hue(src) {
                C_RED
            } else if is_amber_hue(src) {
                C_AMBER
            } else if is_cobalt_hue(src) && lum(src) > 145.0 {
                C_COBALT
            } else {
                C_HAIRLINE_HI
            }
        } else {
            C_HAIRLINE
        };

        self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, radius, 1.4, border_col, 0.95, clip);

        // Subtle 1px top inset highlight (`inset 0 1px 0 rgba(255,255,255,0.06)` in styles.css).
        if raised && (18..300).contains(&w) && h >= 12 {
            self.fill_rounded_rect(
                x0 + 2.0,
                y0 + 1.5,
                x1 - 2.0,
                y0 + 2.8,
                0.0,
                [255.0, 255.0, 255.0],
                0.06,
                clip,
            );
        }
    }

    fn render_hline(&mut self, x1: i16, y: i16, x2: i16, color: [u8; 3], clip: Rect) {
        let s = SCALE as f32;
        let px0 = f32::from(x1) * s;
        let px1 = f32::from(x2 + 1) * s;
        let py = (f32::from(y) + 0.5) * s;
        let len = (i32::from(x2) - i32::from(x1) + 1).abs();

        // Color-code `PATCH PLAY` signal routing pipes exactly like `design/app.js` renderSignalRouting():
        // - Upper signal bus (`OSC1 -> COSM1 -> MOD`): Phosphor Mint `#00E5A3`
        // - Lower signal bus (`OSC2 -> COSM2 -> MOD`): VariPhrase Amber `#FFB020`
        // - Main output bus (`MOD -> TVA -> FX`): Bone White `#ECEAE2`
        let is_routing_bus = self.is_patch_play
            && x1 >= 80
            && (65..=205).contains(&y)
            && (6..=110).contains(&len)
            && lum(color) > 180.0
            && sat(color) < 30;
        let col = if is_routing_bus {
            if x1 >= 120 && x2 >= 200 || x1 >= 255 {
                C_INK_BONE
            } else if y < 142 {
                C_MINT
            } else {
                C_AMBER
            }
        } else if is_mint_hue(color) && len <= 20 {
            [58.0, 68.0, 82.0]
        } else {
            map_line_color(color)
        };
        // Disabled bottom-row button hatch stripes (e.g. `<<` / `>>` on PATCH List): render as a
        // subtle dim veil instead of opaque grey bars that slice the glyph in half.
        if y >= 214 && (28..=56).contains(&len) && x1 >= 150 && x2 <= 265 && sat(color) < 35 && lum(color) > 95.0 {
            self.fill_rounded_rect(px0, py - 0.8, px1, py + 0.8, 0.0, C_VOID, 0.24, clip);
            return;
        }

        let thick = if is_routing_bus { 2.4 } else { 1.4 };
        self.fill_rounded_rect(px0, py - thick * 0.5, px1, py + thick * 0.5, 0.5, col, 0.92, clip);
    }

    fn render_vline(&mut self, x: i16, y1: i16, y2: i16, color: [u8; 3], clip: Rect) {
        let s = SCALE as f32;
        let px = (f32::from(x) + 0.5) * s;
        let py0 = f32::from(y1) * s;
        let py1 = f32::from(y2 + 1) * s;
        let len = (i32::from(y2) - i32::from(y1) + 1).abs();

        let is_routing_bus = self.is_patch_play
            && y1 >= 65
            && y2 <= 205
            && len >= 4
            && lum(color) > 180.0
            && sat(color) < 30
            && x >= 85;
        let col = if is_routing_bus {
            if x >= 255 {
                C_INK_BONE
            } else if y2 < 142 {
                C_MINT
            } else {
                C_AMBER
            }
        } else {
            map_line_color(color)
        };
        let thick = if is_routing_bus { 2.4 } else { 1.4 };
        self.fill_rounded_rect(px - thick * 0.5, py0, px + thick * 0.5, py1, 0.5, col, 0.92, clip);
    }

    fn render_pixel(&mut self, x: i16, y: i16, color: [u8; 3], clip: Rect) {
        let s = SCALE as f32;
        let px = (f32::from(x) + 0.5) * s;
        let py = (f32::from(y) + 0.5) * s;
        let col = map_line_color(color);
        self.fill_circle(px, py, 1.4, col, 0.9, clip);
    }

    #[allow(clippy::too_many_lines, reason = "full token-aligned typography rasterizer")]
    fn render_text(
        &mut self,
        x: i16,
        y: i16,
        text: &str,
        char_widths: &[u16],
        font_id: u32,
        font_w: u8,
        font_h: u8,
        color: [u8; 3],
        back_color: [u8; 3],
        raw_back: u32,
        clip: Rect,
    ) {
        let f = fonts();
        let fh = f32::from(font_h.max(6));
        let fw = f32::from(font_w.max(4));
        let s = SCALE as f32;

        let total_logical_w: f32 = if char_widths.is_empty() {
            (text.chars().count() as f32) * fw
        } else {
            char_widths.iter().map(|&w| f32::from(w)).sum()
        };

        let is_blank = text.chars().all(|c| c == ' ');
        let is_opaque = (raw_back as i32) >= 0;
        let is_chromatic_pill =
            is_opaque && (is_bright_cobalt(back_color) || is_red_hue(back_color) || is_amber_hue(back_color));
        if is_chromatic_pill {
            let is_enc_badge = is_red_hue(back_color) && fh <= 8.0;
            let pad_x = if fh >= 16.0 {
                7.0
            } else if is_enc_badge {
                2.0
            } else {
                0.0
            };
            let pad_y = if fh >= 16.0 {
                5.0
            } else if is_enc_badge {
                2.0
            } else {
                0.0
            };
            let bx0 = f32::from(x) * s - pad_x;
            let by0 = f32::from(y) * s - pad_y;
            let bx1 = f32::from(x) * s + total_logical_w * s + pad_x;
            let by1 = f32::from(y) * s + fh * s + pad_y;
            if is_enc_badge {
                // Encoder assignment badges [1]..[8]: crisp hardware-matched dark badge with Bone White
                // border (matching the chassis ①..⑧ rings) so they never clash with Signal Red knob arcs!
                // Note: Roland draws `"  "` at x followed by `"1"` at x+2 — draw the crisp bordered pill on
                // the wider `"  "` backdrop call and skip re-stroking on the narrow single-digit overlay.
                if is_blank || total_logical_w >= 7.0 {
                    // Subtle void separation halo so the badge floats cleanly over the red knob arc
                    self.fill_rounded_rect(bx0 - 2.0, by0 - 2.0, bx1 + 2.0, by1 + 2.0, 4.0, C_VOID, 0.92, clip);
                    self.fill_rounded_rect(bx0, by0, bx1, by1, 3.0, C_MOD_HEADER, 1.0, clip);
                    self.stroke_rounded_rect(bx0, by0, bx1, by1, 3.0, 1.5, C_INK_BONE, 0.92, clip);
                }
            } else {
                let bg = if is_bright_cobalt(back_color) {
                    C_COBALT
                } else if is_red_hue(back_color) {
                    C_RED
                } else {
                    C_AMBER
                };
                let rad = if fh >= 16.0 { 2.0 } else { 0.0 };
                self.fill_rounded_rect(bx0, by0, bx1, by1, rad, bg, 1.0, clip);
            }
        } else if is_opaque && !is_dark_teal_header(back_color) {
            let bx0 = f32::from(x) * s;
            let by0 = f32::from(y) * s;
            let bx1 = bx0 + total_logical_w * s;
            let by1 = if y <= 14 {
                (by0 + fh * s + 2.0).min(13.0 * s)
            } else {
                by0 + fh * s + 2.0
            };
            let bg = if y <= 14 {
                C_TOP_BAR
            } else if self.is_patch_play && (30..=56).contains(&y) && x >= 85 {
                C_HERO_BAR
            } else {
                map_surface_color(back_color, total_logical_w as i32, i32::from(font_h), y)
            };
            self.fill_rounded_rect(bx0, by0, bx1, by1, 0.0, bg, 1.0, clip);
        }

        if is_blank {
            return;
        }

        let is_large = fh >= 13.0 || font_id == 9;
        let is_tiny = fh <= 7.0 || fw <= 5.0;
        let is_numeric = text
            .trim()
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | '+' | '-' | ' ' | '%' | '/' | 'Z' | '[' | ']'));
        let font = if is_large {
            &f.bold
        } else if is_numeric {
            &f.mono
        } else if is_tiny {
            &f.bold
        } else {
            &f.reg
        };

        // Size each HD font so its true cap height closely matches Roland's LCD bitmap height `fh * s`.
        let px_size = if is_large {
            (fh * s * 1.20).clamp(32.0, 96.0)
        } else if is_tiny {
            (fh * s * 1.18).clamp(24.0, 34.0)
        } else {
            (fh * s * 1.20).clamp(30.0, 50.0)
        };

        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32) as usize;
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32) as usize;
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32) as usize;
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32) as usize;

        let chars: Vec<char> = text.chars().collect();
        let widths: Vec<f32> = (0..chars.len())
            .map(|i| char_widths.get(i).copied().map_or(fw, f32::from))
            .collect();

        // Semantic overrides matching exact `01 // HD V-SYNTH` accent ink rules:
        // - Hero patch colon `:` at `y=34` -> Signal Red `#FF4422`
        // - Top-bar `[Z-01]` zone readout at `y<=6, x>=210` -> VariPhrase Amber `#FFB020`
        // - Category button (`VOX` / `CHOIR`) at `x=44..80, y=35..54` -> Phosphor Mint `#00E5A3`
        // - Bottom `Exit` tab label (`y>=218, x>=280, "Exit"`) -> Phosphor Mint `#00E5A3`
        // - Bottom inactive tabs (`y>=218, x<280`) -> Secondary Ink `#9EA4B0` (active stays `#ECEAE2`)
        let semantic_ink: Option<[f32; 3]> = if text.trim() == ":" && fh >= 16.0 {
            Some(C_RED)
        } else if y <= 6 && x >= 210 && text.contains('[') {
            Some(C_AMBER)
        } else if self.is_patch_play && (44..=78).contains(&x) && (34..=54).contains(&y) {
            Some(C_MINT)
        } else if y >= 218 && x >= 280 && text.trim().eq_ignore_ascii_case("Exit") {
            Some(C_MINT)
        } else if y >= 218 && lum(color) > 180.0 {
            // Keep active tab / OK button text bright Bone White, inactive tabs clean cool `#9EA4B0`
            let bg_l = self.sample_avg_lum(f32::from(x) * s, f32::from(y) * s, 28.0, 24.0);
            Some(if bg_l > 30.0 { C_INK_WHITE } else { C_INK_SECONDARY })
        } else {
            None
        };

        // Shift module title slightly right so it clears our 6px square status dot nicely!
        let header_dot_shift = if is_dark_teal_header(back_color) && font_id == 9 && fh >= 9.0 {
            4.5
        } else {
            0.0
        };

        let line_step = fh * s;
        let mut line_idx = 0usize;
        let mut idx = 0usize;
        let mut logical_x_acc = header_dot_shift;

        while idx < chars.len() {
            if chars[idx] == '\n' {
                line_idx += 1;
                logical_x_acc = 0.0;
                idx += 1;
                continue;
            }
            if chars[idx] == ' ' {
                logical_x_acc += widths[idx];
                idx += 1;
                continue;
            }

            let ch_u32 = chars[idx] as u32;
            if (0xE000..=0xE0FF).contains(&ch_u32) {
                let cell_top = f32::from(y) * s + (line_idx as f32) * line_step;
                let gx = (f32::from(x) + logical_x_acc) * s;
                if ch_u32 == 0xE01F {
                    // Menu checkmark (`0x1f`, e.g. `Beep` enabled in top-right MENU dropdown).
                    self.draw_hd_checkmark(
                        gx + widths[idx] * s * 0.5,
                        cell_top + fh * s * 0.5,
                        fh * s,
                        C_MINT,
                        clip,
                    );
                } else {
                    self.draw_hd_quarter_note(
                        gx + widths[idx] * s * 0.45,
                        cell_top + fh * s * 0.5,
                        fh * s,
                        C_INK_SECONDARY,
                        clip,
                    );
                }
                logical_x_acc += widths[idx];
                idx += 1;
                continue;
            }

            let tok_start = idx;
            let tok_x_logical = logical_x_acc;
            let mut tok_end = idx;
            let mut tok_w_logical = 0.0f32;
            let mut pending_sp_w = 0.0f32;
            while idx < chars.len() {
                let c = chars[idx];
                if c == '\n' || (0xE000..=0xE0FF).contains(&(c as u32)) {
                    break;
                }
                if c == ' ' {
                    let sp_start = idx;
                    let mut sp_w = 0.0f32;
                    while idx < chars.len() && chars[idx] == ' ' {
                        sp_w += widths[idx];
                        idx += 1;
                    }
                    logical_x_acc += sp_w;
                    if idx - sp_start >= 2 || idx >= chars.len() || chars[idx] == '\n' {
                        break;
                    }
                    pending_sp_w = sp_w;
                } else {
                    tok_w_logical += pending_sp_w + widths[idx];
                    pending_sp_w = 0.0;
                    logical_x_acc += widths[idx];
                    idx += 1;
                    tok_end = idx;
                }
            }

            let token: String = chars[tok_start..tok_end].iter().collect();
            if token.is_empty() {
                continue;
            }

            let cell_top = f32::from(y) * s + (line_idx as f32) * line_step;
            let token_x = (f32::from(x) + tok_x_logical) * s;
            let target_w = (tok_w_logical * s).max(10.0);

            let bg_lum = self.sample_avg_lum(token_x, cell_top, target_w, fh * s);
            let ink = semantic_ink.unwrap_or_else(|| map_text_color(color, bg_lum));

            let base_scale = PxScale::from(px_size);
            let base_scaled = font.as_scaled(base_scale);
            let mut natural_w = 0.0f32;
            let mut prev = None;
            for ch in token.chars() {
                let gid = font.glyph_id(ch);
                if let Some(p) = prev {
                    natural_w += base_scaled.kern(p, gid);
                }
                natural_w += base_scaled.h_advance(gid);
                prev = Some(gid);
            }

            let squash = if natural_w > target_w * 1.04 && target_w > 10.0 {
                (target_w * 1.02 / natural_w).clamp(0.72, 1.0)
            } else {
                1.0
            };
            let adj_scale = PxScale { x: px_size * squash, y: px_size };
            let adj_scaled = font.as_scaled(adj_scale);

            // Vertically center true cap-height inside Roland's `cell_top .. cell_top + fh * s` box.
            let cap_h = font
                .outline_glyph(font.glyph_id('H').with_scale(adj_scale))
                .map_or(adj_scaled.ascent() * 0.72, |g| g.px_bounds().height());
            let baseline = cell_top + (fh * s + cap_h) * 0.5;

            // Align horizontally to match Roland's bitmap layout intent:
            // - Leading spaces only -> right-aligned (e.g. `"  Analog"`, `"   0"`, `" 87.3"`).
            // - Short button/tab/bank/header labels -> centered inside Roland's exact `target_w`.
            // - List rows (`003:Low Drone`), menu items, and left-margin titles -> left-aligned.
            let rendered_w = natural_w * squash;
            let has_leading_space = tok_start > 0 && chars[0] == ' ' && chars[tok_start - 1] == ' ';
            let has_trailing_space = tok_end < chars.len() && chars[tok_end] == ' ';
            let is_left_aligned = token.contains(':')
                || (x <= 6 && y <= 18)
                || (x >= 214 && y >= 28 && token.len() >= 4 && !is_numeric && y < 210);
            let x_nudge = if rendered_w < target_w {
                if has_leading_space && !has_trailing_space {
                    target_w - rendered_w
                } else if !is_left_aligned && !has_trailing_space && token.len() <= 9 {
                    (target_w - rendered_w) * 0.5
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let mut pen_x = token_x + x_nudge;
            let mut prev_id = None;
            for ch in token.chars() {
                let gid = font.glyph_id(ch);
                if let Some(p) = prev_id {
                    pen_x += adj_scaled.kern(p, gid);
                }
                let glyph = gid.with_scale_and_position(adj_scale, point(pen_x, baseline));
                pen_x += adj_scaled.h_advance(gid);
                prev_id = Some(gid);

                if let Some(outlined) = font.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    let bx0 = (bounds.min.x as i32).max(clip_x0 as i32).max(0) as usize;
                    let by0 = (bounds.min.y as i32).max(clip_y0 as i32).max(0) as usize;
                    let bx1 = (bounds.max.x.ceil() as i32).min(clip_x1 as i32).min(self.w as i32).max(0) as usize;
                    let by1 = (bounds.max.y.ceil() as i32).min(clip_y1 as i32).min(self.h as i32).max(0) as usize;
                    self.mark_dirty(bx0, by0, bx1, by1);
                    outlined.draw(|gx, gy, cov| {
                        let px = bounds.min.x as i32 + gx as i32;
                        let py = bounds.min.y as i32 + gy as i32;
                        if px < 0 || py < 0 {
                            return;
                        }
                        let ux = px as usize;
                        let uy = py as usize;
                        if ux < clip_x0 || ux >= clip_x1 || uy < clip_y0 || uy >= clip_y1 {
                            return;
                        }
                        if ux >= self.w || uy >= self.h {
                            return;
                        }
                        let a = cov.clamp(0.0, 1.0).powf(0.65);
                        self.blend_px(ux, uy, ink, a);
                    });
                }
            }
        }
    }

    fn render_bitmap(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        icon_id: Option<u16>,
        rgba: &[u8],
        clip: Rect,
    ) {
        if w >= 280 && h >= 160 {
            self.draw_obsidian_backdrop(clip);
            return;
        }
        if rgba.len() < usize::from(w) * usize::from(h) * 4 {
            return;
        }

        if let Some(id) = icon_id {
            if matches!(id, 2028 | 2029 | 2113) && w == 42 && h == 13 {
                let state = match id {
                    2029 => MenuBtnState::Open,
                    2113 => MenuBtnState::Disabled,
                    _ => MenuBtnState::Normal,
                };
                self.draw_hd_menu_button(x, y, w, h, state, clip);
                return;
            }
            if (2081..=2093).contains(&id) && w == 14 && h == 14 {
                let angle_norm = f32::from(id - 2081) / 12.0;
                let has_enc = self.has_nearby_encoder_badge(x, y);
                self.draw_hd_knob(x, y, w, h, angle_norm, has_enc, clip);
                return;
            }
            if (2053..=2065).contains(&id) && w >= 20 && h >= 18 {
                let angle_norm = f32::from(id - 2053) / 12.0;
                let has_enc = self.has_nearby_encoder_badge(x, y);
                self.draw_hd_knob(x + (w as i16 - h as i16) / 2, y, h, h, angle_norm, has_enc, clip);
                return;
            }
            if (2068..=2080).contains(&id) && w >= 20 && h >= 16 {
                let angle_norm = f32::from(id - 2068) / 12.0;
                let has_enc = self.has_nearby_encoder_badge(x, y);
                self.draw_hd_knob(x + (w as i16 - h as i16) / 2, y, h, h, angle_norm, has_enc, clip);
                return;
            }
            if (2630..=2642).contains(&id) && w >= 20 && h >= 16 {
                let angle_norm = f32::from(id - 2630) / 12.0;
                let has_enc = self.has_nearby_encoder_badge(x, y);
                self.draw_hd_knob(x + (w as i16 - h as i16) / 2, y, h, h, angle_norm, has_enc, clip);
                return;
            }
            if (2656..=2668).contains(&id) && w >= 20 && h >= 18 {
                let angle_norm = f32::from(id - 2656) / 12.0;
                let has_enc = self.has_nearby_encoder_badge(x, y);
                self.draw_hd_knob(x + (w as i16 - h as i16) / 2, y, h, h, angle_norm, has_enc, clip);
                return;
            }
            if (2770..=2830).contains(&id) && w >= 20 && h >= 18 {
                let angle_norm = detect_knob_angle(w, h, rgba);
                let has_enc = self.has_nearby_encoder_badge(x, y);
                self.draw_hd_knob(x + (w as i16 - h as i16) / 2, y, h, h, angle_norm, has_enc, clip);
                return;
            }
            if (id == 2111 || id == 2112) && w == 33 && h == 31 {
                self.draw_hd_toggle_switch(x, y, w, h, id == 2112, None, clip);
                return;
            }
            if (id == 2066 || id == 2067) && w == 33 && h == 29 {
                self.draw_hd_toggle_switch(x, y, w, h, id == 2067, Some("V"), clip);
                return;
            }
            if (2200..=2205).contains(&id) && w == 33 && h == 31 {
                let on = (id - 2200) % 2 == 1;
                let lbl = match id {
                    2200 | 2201 => "MFX",
                    2202 | 2203 => "CHO",
                    _ => "REV",
                };
                self.draw_hd_toggle_switch(x, y, w, h, on, Some(lbl), clip);
                return;
            }
            if (2113..=2160).contains(&id) && w == 12 && h == 32 {
                let level_norm = detect_fader_level(w, h, rgba);
                self.draw_hd_fader(x, y, w, h, level_norm, clip);
                return;
            }
            if (2523..=2547).contains(&id) && w == 21 && h == 32 {
                let level_norm = f32::from(id - 2523) / 24.0;
                self.draw_hd_fader(x + 3, y, 15, h, level_norm, clip);
                return;
            }
            if (id == 2374 || id == 2375) && h == 18 {
                let rect = self.find_enclosing_button(x, y, w, h).map_or(
                    Rect { x0: x, y0: y, x1: x + w as i16 - 1, y1: y + h as i16 - 1 },
                    |(r, _)| r,
                );
                self.draw_hd_list_button(rect, clip);
                return;
            }
            if (2292..=2295).contains(&id) && w == 37 && h == 12 {
                let lit = is_badge_lit(rgba);
                self.draw_hd_edited_badge(x, y, w, h, lit, clip);
                return;
            }
            if id == 2357 && w == 22 && h == 11 {
                self.draw_hd_mini_keyboard(x, y, w, h, clip);
                return;
            }
            if (2101..=2108).contains(&id) && w == 28 && h == 12 {
                self.draw_hd_controller_pill(x, y, w, h, id, rgba, clip);
                return;
            }
            // Oscillator Type selector tiles (32x30: 2502=ANALOG, 2501=PCM, 2230=EXT IN)
            if matches!(id, 2501 | 2502 | 2230) && w == 32 && h == 30 {
                let (rect, selected) = self.find_enclosing_button(x, y, w, h).unwrap_or((
                    Rect { x0: x - 2, y0: y - 2, x1: x + w as i16 + 1, y1: y + h as i16 + 1 },
                    false,
                ));
                self.draw_hd_osc_type_tile(rect, id, selected, clip);
                return;
            }
            // Playback Mode selector tiles (36x25: 2302=RETRIGGER, 2301=LEGATO, 2303=STEP, 2304=EVENT)
            if (2301..=2304).contains(&id) && w == 36 && h == 25 {
                let (rect, selected) = self.find_enclosing_button(x, y, w, h).unwrap_or((
                    Rect { x0: x - 2, y0: y - 2, x1: x + w as i16 + 1, y1: y + h as i16 + 1 },
                    false,
                ));
                self.draw_hd_playback_tile(rect, id, selected, clip);
                return;
            }
        }

        // General-purpose 4× HD edge-directed Scale2x (EPX × 2) + theme-normalized renderer
        // for ALL other arbitrary OS icons across every V-Synth XT page (waveforms, filter curves,
        // LFO shapes, COSM diagrams, etc.) — eliminates blurry bilinear stretching!
        self.blit_epx4x_themed(x, y, w, h, rgba, clip);
    }

    /// 2-stage Scale2x (AdvMAME2x / EPX) 4× edge-directed upscaler with HD theme color mapping.
    fn blit_epx4x_themed(&mut self, x: i16, y: i16, w: u16, h: u16, rgba: &[u8], clip: Rect) {
        let wi = usize::from(w);
        let hi = usize::from(h);
        // Quantize source pixels into clean HD theme palette before EPX so identical theme
        // regions form crisp smooth diagonal edges.
        let mut s1 = vec![[0u8; 4]; wi * hi];
        for py in 0..hi {
            for px in 0..wi {
                let c = sample_rgba_themed(rgba, wi, px, py);
                s1[py * wi + px] = [
                    clamp_u8(c[0]),
                    clamp_u8(c[1]),
                    clamp_u8(c[2]),
                    clamp_u8(c[3] * 255.0),
                ];
            }
        }
        let (s2, w2, h2) = scale2x_rgba(&s1, wi, hi);
        let (s4, w4, h4) = scale2x_rgba(&s2, w2, h2);

        let dst_x0 = i32::from(x) * SCALE as i32;
        let dst_y0 = i32::from(y) * SCALE as i32;
        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32).max(0);
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32).max(0);
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32).min(self.w as i32);
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32).min(self.h as i32);
        let dx0 = dst_x0.max(clip_x0) as usize;
        let dy0 = dst_y0.max(clip_y0) as usize;
        let dx1 = (dst_x0 + w4 as i32).min(clip_x1).max(0) as usize;
        let dy1 = (dst_y0 + h4 as i32).min(clip_y1).max(0) as usize;
        self.mark_dirty(dx0, dy0, dx1, dy1);

        for sy in 0..h4 {
            let py = dst_y0 + sy as i32;
            if py < clip_y0 || py >= clip_y1 {
                continue;
            }
            let row = sy * w4;
            for sx in 0..w4 {
                let px = dst_x0 + sx as i32;
                if px < clip_x0 || px >= clip_x1 {
                    continue;
                }
                let p = s4[row + sx];
                if p[3] == 0 {
                    continue;
                }
                self.blend_px(
                    px as usize,
                    py as usize,
                    [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])],
                    f32::from(p[3]) / 255.0,
                );
            }
        }
    }

    /// Draw a crisp 4× HD antialiased line segment (for vector icon illustrations).
    fn draw_line_seg(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thick: f32,
        col: [f32; 3],
        alpha: f32,
        clip: Rect,
    ) {
        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32).max(0);
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32).max(0);
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32).min(self.w as i32);
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32).min(self.h as i32);

        let r = thick * 0.5;
        let pad = r + 1.5;
        let ix0 = (x0.min(x1) - pad).floor() as i32;
        let ix1 = (x0.max(x1) + pad).ceil() as i32;
        let iy0 = (y0.min(y1) - pad).floor() as i32;
        let iy1 = (y0.max(y1) + pad).ceil() as i32;
        let mx0 = ix0.max(clip_x0).max(0) as usize;
        let my0 = iy0.max(clip_y0).max(0) as usize;
        let mx1 = ix1.min(clip_x1).max(0) as usize;
        let my1 = iy1.min(clip_y1).max(0) as usize;
        self.mark_dirty(mx0, my0, mx1, my1);

        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(1e-6);

        for py in iy0.max(clip_y0)..iy1.min(clip_y1) {
            let dy = py as f32 + 0.5 - y0;
            for px in ix0.max(clip_x0)..ix1.min(clip_x1) {
                let dx = px as f32 + 0.5 - x0;
                let t = ((dx * vx + dy * vy) / len2).clamp(0.0, 1.0);
                let cx = dx - vx * t;
                let cy = dy - vy * t;
                let d = (cx * cx + cy * cy).sqrt() - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px as usize, py as usize, col, cov * alpha);
                }
            }
        }
    }

    /// 4× HD vector Oscillator Type selector tile (`ANALOG`, `PCM`, `EXT IN`).
    fn draw_hd_osc_type_tile(&mut self, rect: Rect, id: u16, selected: bool, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(rect.x0) * s;
        let y0 = f32::from(rect.y0) * s;
        let x1 = f32::from(rect.x1 + 1) * s;
        let y1 = f32::from(rect.y1 + 1) * s;

        let bg = if selected { [16.0, 30.0, 30.0] } else { C_MOD_BG };
        let hdr_bg = if selected { [18.0, 44.0, 40.0] } else { C_MOD_HEADER };
        let border = if selected { C_MINT } else { C_HAIRLINE_HI };
        let hdr_h = 38.0;

        self.fill_rounded_rect(x0, y0, x1, y1, 2.0, bg, 1.0, clip);
        self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + hdr_h, 0.0, hdr_bg, 1.0, clip);
        self.fill_rounded_rect(x0 + 1.0, y0 + hdr_h, x1 - 1.0, y0 + hdr_h + 1.5, 0.0, C_HAIRLINE, 1.0, clip);
        if selected {
            self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 5.0, 0.0, C_MINT, 1.0, clip);
        }
        self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 2.0, 1.8, border, 0.96, clip);

        let rw = rect.width() as i16;
        let (label, lbl_w, widths): (&str, i16, &[u16]) = match id {
            2502 => ("ANALOG", 27, &[4, 5, 4, 4, 5, 5]),
            2501 => ("PCM", 16, &[5, 5, 6]),
            _ => ("EXT IN", 23, &[4, 5, 4, 2, 3, 5]),
        };
        let lbl_x = rect.x0 + (rw - lbl_w) / 2;
        let fg = if selected { [0, 229, 163] } else { [214, 218, 228] };
        self.render_text(lbl_x, rect.y0 + 3, label, widths, 11, 5, 7, fg, [0, 0, 0], 0xFFFF_FFFF, clip);

        // Vector artwork centered in lower body `(x0..x1, y0+hdr_h..y1)`
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + hdr_h + y1) * 0.5 + 1.0;
        let ink = if selected { C_INK_BONE } else { C_INK_SECONDARY };

        match id {
            2502 => {
                // ANALOG: Crisp VA sawtooth + pulse oscillator waveform inside subtle scope box
                let bx0 = x0 + 16.0;
                let bx1 = x1 - 16.0;
                let by0 = y0 + hdr_h + 12.0;
                let by1 = y1 - 12.0;
                self.fill_rounded_rect(bx0, by0, bx1, by1, 2.0, C_WELL_DARK, 1.0, clip);
                self.stroke_rounded_rect(bx0, by0, bx1, by1, 2.0, 1.2, C_HAIRLINE, 0.9, clip);
                // Baseline
                self.draw_line_seg(bx0 + 6.0, cy, bx1 - 6.0, cy, 1.2, C_HAIRLINE, 0.8, clip);
                // Crisp dual-cycle vector sawtooth wave in Cobalt/Cyan
                let wcol = if selected { C_MINT } else { C_CYAN };
                let x_a = bx0 + 10.0;
                let x_m = cx;
                let x_b = bx1 - 10.0;
                let top = by0 + 11.0;
                let bot = by1 - 11.0;
                self.draw_line_seg(x_a, cy, x_a, top, 2.8, wcol, 0.96, clip);
                self.draw_line_seg(x_a, top, x_m, bot, 2.8, wcol, 0.96, clip);
                self.draw_line_seg(x_m, bot, x_m, top, 2.8, wcol, 0.96, clip);
                self.draw_line_seg(x_m, top, x_b, bot, 2.8, wcol, 0.96, clip);
                self.draw_line_seg(x_b, bot, x_b, cy, 2.8, wcol, 0.96, clip);
            }
            2501 => {
                // PCM: Crisp VariPhrase sampled audio transient waveform + amber time-markers
                let bx0 = x0 + 14.0;
                let bx1 = x1 - 14.0;
                let by0 = y0 + hdr_h + 11.0;
                let by1 = y1 - 11.0;
                self.fill_rounded_rect(bx0, by0, bx1, by1, 2.0, C_WELL_DARK, 1.0, clip);
                self.stroke_rounded_rect(bx0, by0, bx1, by1, 2.0, 1.2, C_HAIRLINE, 0.9, clip);
                self.draw_line_seg(bx0 + 5.0, cy, bx1 - 5.0, cy, 1.2, C_HAIRLINE, 0.85, clip);
                // Harmonic sample envelope bars
                let heights = [0.22f32, 0.48, 0.86, 0.62, 0.94, 0.72, 0.45, 0.76, 0.52, 0.34, 0.18];
                let span = (bx1 - bx0) - 18.0;
                let max_h = (by1 - by0) * 0.40;
                let wave_col = if selected { C_MINT } else { C_AMBER };
                for (i, &amp) in heights.iter().enumerate() {
                    let px = bx0 + 9.0 + (i as f32 / (heights.len() - 1) as f32) * span;
                    let hh = amp * max_h;
                    self.draw_line_seg(px, cy - hh, px, cy + hh, 3.2, wave_col, 0.95, clip);
                }
                // VariPhrase amber slice marker
                self.draw_line_seg(cx - 10.0, by0 + 4.0, cx - 10.0, by1 - 4.0, 1.8, C_AMBER, 0.92, clip);
                self.fill_circle(cx - 10.0, by0 + 6.0, 3.5, C_AMBER, 1.0, clip);
            }
            _ => {
                // EXT IN: Crisp studio condenser microphone + input wave arcs
                // Mic capsule (rounded pill)
                self.fill_rounded_rect(cx - 11.0, cy - 22.0, cx + 11.0, cy + 4.0, 11.0, [34.0, 40.0, 52.0], 1.0, clip);
                self.stroke_rounded_rect(cx - 11.0, cy - 22.0, cx + 11.0, cy + 4.0, 11.0, 2.2, ink, 0.95, clip);
                // Grille lines
                self.draw_line_seg(cx - 7.0, cy - 14.0, cx + 7.0, cy - 14.0, 1.4, C_HAIRLINE_HI, 0.9, clip);
                self.draw_line_seg(cx - 8.0, cy - 8.0, cx + 8.0, cy - 8.0, 1.4, C_HAIRLINE_HI, 0.9, clip);
                // Mic cradle & stand
                self.draw_line_seg(cx - 15.0, cy - 4.0, cx - 15.0, cy + 6.0, 2.2, ink, 0.9, clip);
                self.draw_line_seg(cx + 15.0, cy - 4.0, cx + 15.0, cy + 6.0, 2.2, ink, 0.9, clip);
                self.draw_line_seg(cx - 15.0, cy + 6.0, cx + 15.0, cy + 6.0, 2.2, ink, 0.9, clip);
                self.draw_line_seg(cx, cy + 6.0, cx, cy + 20.0, 2.4, ink, 0.9, clip);
                self.draw_line_seg(cx - 12.0, cy + 20.0, cx + 12.0, cy + 20.0, 2.4, ink, 0.9, clip);
                // Subtle incoming audio indicator dot
                self.fill_circle(cx + 25.0, cy - 10.0, 3.2, C_RED, 0.92, clip);
            }
        }
    }

    /// 4× HD vector Playback Mode selector tile (`RETRIGGER`, `LEGATO`, `STEP`, `EVENT`).
    fn draw_hd_playback_tile(&mut self, rect: Rect, id: u16, selected: bool, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(rect.x0) * s;
        let y0 = f32::from(rect.y0) * s;
        let x1 = f32::from(rect.x1 + 1) * s;
        let y1 = f32::from(rect.y1 + 1) * s;

        let bg = if selected { [16.0, 30.0, 30.0] } else { C_MOD_BG };
        let hdr_bg = if selected { [18.0, 44.0, 40.0] } else { C_MOD_HEADER };
        let border = if selected { C_MINT } else { C_HAIRLINE_HI };
        let hdr_h = 34.0;

        self.fill_rounded_rect(x0, y0, x1, y1, 2.0, bg, 1.0, clip);
        self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + hdr_h, 0.0, hdr_bg, 1.0, clip);
        self.fill_rounded_rect(x0 + 1.0, y0 + hdr_h, x1 - 1.0, y0 + hdr_h + 1.5, 0.0, C_HAIRLINE, 1.0, clip);
        if selected {
            self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + 5.0, 0.0, C_MINT, 1.0, clip);
        }
        self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 2.0, 1.8, border, 0.96, clip);

        let rw = rect.width() as i16;
        let (label, lbl_w, widths): (&str, i16, &[u16]) = match id {
            2302 => ("RETRIGGER", 36, &[4, 4, 4, 4, 4, 4, 4, 4, 4]),
            2301 => ("LEGATO", 26, &[4, 4, 5, 4, 4, 5]),
            2303 => ("STEP", 18, &[5, 4, 4, 5]),
            _ => ("EVENT", 22, &[4, 5, 4, 5, 4]),
        };
        let lbl_x = rect.x0 + (rw - lbl_w) / 2;
        let fg = if selected { [0, 229, 163] } else { [214, 218, 228] };
        self.render_text(lbl_x, rect.y0 + 2, label, widths, 11, 4, 7, fg, [0, 0, 0], 0xFFFF_FFFF, clip);

        // Vector playback-mode diagram in lower scope area
        let bx0 = x0 + 12.0;
        let bx1 = x1 - 12.0;
        let by0 = y0 + hdr_h + 7.0;
        let by1 = y1 - 8.0;
        let cy = (by0 + by1) * 0.5;
        let span = bx1 - bx0;
        self.fill_rounded_rect(bx0, by0, bx1, by1, 1.5, C_WELL_DARK, 1.0, clip);

        // Draw crisp mint audio envelope bursts
        let wave_amps = [0.2f32, 0.65, 0.9, 0.5, 0.25, 0.7, 0.95, 0.6, 0.3, 0.75, 0.55, 0.22];
        let max_h = (by1 - by0) * 0.34;
        for (i, &a) in wave_amps.iter().enumerate() {
            let px = bx0 + 8.0 + (i as f32 / (wave_amps.len() - 1) as f32) * (span - 16.0);
            let hh = a * max_h;
            let wy = if id == 2301 && i >= 6 { cy + 9.0 } else if id == 2301 { cy - 6.0 } else { cy + 5.0 };
            self.draw_line_seg(px, wy - hh * 0.75, px, wy + hh * 0.75, 2.8, C_MINT, 0.88, clip);
        }

        // Mode-specific VariPhrase Amber playhead / trigger arrows
        match id {
            2302 => {
                // RETRIGGER: Continuous arrow from start to end
                let ay = by0 + 11.0;
                self.draw_line_seg(bx0 + 10.0, ay, bx1 - 12.0, ay, 2.4, C_AMBER, 0.98, clip);
                self.draw_line_seg(bx1 - 18.0, ay - 5.5, bx1 - 10.0, ay, 2.4, C_AMBER, 0.98, clip);
                self.draw_line_seg(bx1 - 18.0, ay + 5.5, bx1 - 10.0, ay, 2.4, C_AMBER, 0.98, clip);
            }
            2301 => {
                // LEGATO: Smooth stepped transition arrow across two pitch phrases
                let y_hi = by0 + 11.0;
                let y_lo = cy + 6.0;
                let xm = (bx0 + bx1) * 0.5;
                self.draw_line_seg(bx0 + 10.0, y_hi, xm, y_hi, 2.4, C_AMBER, 0.98, clip);
                self.draw_line_seg(xm, y_hi, xm + 6.0, y_lo, 2.4, C_AMBER, 0.98, clip);
                self.draw_line_seg(xm + 6.0, y_lo, bx1 - 12.0, y_lo, 2.4, C_AMBER, 0.98, clip);
                self.draw_line_seg(bx1 - 18.0, y_lo - 5.0, bx1 - 10.0, y_lo, 2.4, C_AMBER, 0.98, clip);
                self.draw_line_seg(bx1 - 18.0, y_lo + 5.0, bx1 - 10.0, y_lo, 2.4, C_AMBER, 0.98, clip);
            }
            2303 => {
                // STEP: 3 segmented trigger arrows
                let ay = by0 + 11.0;
                for seg in 0..3 {
                    let sx0 = bx0 + 8.0 + (seg as f32) * ((span - 16.0) / 3.0);
                    let sx1 = sx0 + ((span - 16.0) / 3.0) - 6.0;
                    self.draw_line_seg(sx0, ay, sx1, ay, 2.2, C_AMBER, 0.98, clip);
                    self.draw_line_seg(sx1 - 5.0, ay - 4.0, sx1 + 1.0, ay, 2.2, C_AMBER, 0.98, clip);
                    self.draw_line_seg(sx1 - 5.0, ay + 4.0, sx1 + 1.0, ay, 2.2, C_AMBER, 0.98, clip);
                }
            }
            _ => {
                // EVENT: 4 crisp vertical event slice markers
                for s_idx in 0..4 {
                    let sx = bx0 + 14.0 + (s_idx as f32) * ((span - 28.0) / 3.0);
                    self.draw_line_seg(sx, by0 + 4.0, sx, by1 - 4.0, 2.0, C_AMBER, 0.92, clip);
                    self.fill_circle(sx, by0 + 6.0, 2.8, C_AMBER, 1.0, clip);
                }
            }
        }
    }

    fn draw_hd_quarter_note(&mut self, cx: f32, cy: f32, size: f32, col: [f32; 3], clip: Rect) {
        let r = (size * 0.19).max(3.5);
        self.fill_circle(cx - r * 0.4, cy + size * 0.20, r, col, 0.95, clip);
        let sx = cx + r * 0.4;
        self.fill_rounded_rect(sx - 1.4, cy - size * 0.36, sx + 1.4, cy + size * 0.22, 1.2, col, 0.95, clip);
    }

    fn draw_hd_checkmark(&mut self, cx: f32, cy: f32, size: f32, col: [f32; 3], clip: Rect) {
        let r = (size * 0.26).max(5.5);
        let p0x = cx - r * 0.95;
        let p0y = cy + r * 0.05;
        let p1x = cx - r * 0.20;
        let p1y = cy + r * 0.80;
        let p2x = cx + r * 1.05;
        let p2y = cy - r * 0.78;
        let thick = (size * 0.095).clamp(2.4, 4.2);
        self.draw_line_seg(p0x, p0y, p1x, p1y, thick, col, 0.98, clip);
        self.draw_line_seg(p1x, p1y, p2x, p2y, thick, col, 0.98, clip);
    }

    /// Exact `01 // HD V-SYNTH` `▼ MENU` button in Normal (`2028`), Open (`2029`), and Disabled (`2113`) states.
    fn draw_hd_menu_button(&mut self, x: i16, y: i16, w: u16, h: u16, state: MenuBtnState, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(x) * s;
        let y0 = f32::from(y) * s;
        let x1 = f32::from(x + w as i16) * s;
        let y1 = f32::from(y + h as i16) * s;
        let (surface, tri_col, txt_rgb) = match state {
            MenuBtnState::Normal => (C_ELEVATED, C_AMBER, [236, 234, 226]),
            MenuBtnState::Open => (C_TAB_ACTIVE, C_RED, [250, 250, 248]),
            MenuBtnState::Disabled => (C_TOP_BAR, C_INK_MUTED, [94, 100, 114]),
        };
        self.fill_rounded_rect(x0, y0, x1, y1, 0.0, surface, 1.0, clip);
        self.fill_rounded_rect(x0, y0, x0 + 1.5, y1, 0.0, C_HAIRLINE, 1.0, clip);
        self.fill_rounded_rect(x0, y1 - 1.5, x1, y1, 0.0, C_HAIRLINE, 1.0, clip);
        if state == MenuBtnState::Open {
            self.fill_rounded_rect(x0 + 1.5, y0, x1, y0 + 3.0, 0.0, C_COBALT, 1.0, clip);
        }

        let tx = x0 + 22.0;
        let ty = (y0 + y1) * 0.5;
        for dy in -5i32..=5 {
            let half = ((5 - dy) as f32 * 0.95).max(0.0);
            let py = (ty + dy as f32) as i32;
            if py < 0 || py >= self.h as i32 {
                continue;
            }
            for px in ((tx - half) as i32).max(0)..=((tx + half) as i32).min(self.w as i32 - 1) {
                self.blend_px(px as usize, py as usize, tri_col, 0.96);
            }
        }

        self.render_text(
            x + 12,
            y + 3,
            "MENU",
            &[6, 6, 6, 6],
            12,
            6,
            8,
            txt_rgb,
            [0, 0, 0],
            0xFFFF_FFFF,
            clip,
        );
    }

    /// Exact `01 // HD V-SYNTH` `LIST` button: `#151922` with subtle top Cobalt wash, Cobalt border, Cyan icon!
    fn draw_hd_list_button(&mut self, rect: Rect, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(rect.x0) * s;
        let y0 = f32::from(rect.y0) * s;
        let x1 = f32::from(rect.x1 + 1) * s;
        let y1 = f32::from(rect.y1 + 1) * s;

        self.fill_rounded_rect(x0, y0, x1, y1, 1.5, C_ELEVATED, 1.0, clip);
        self.fill_rounded_rect(x0 + 1.0, y0 + 1.0, x1 - 1.0, y0 + (y1 - y0) * 0.45, 0.0, C_COBALT, 0.16, clip);
        self.stroke_rounded_rect(x0 + 0.75, y0 + 0.75, x1 - 0.75, y1 - 0.75, 1.5, 1.5, C_COBALT, 0.58, clip);

        let pad_h = ((x1 - x0) * 0.18).max(16.0);
        let lx0 = x0 + pad_h;
        let lx1 = x1 - pad_h;
        let ly = y0 + (y1 - y0) * 0.54;
        for row in 0..3 {
            let ry = ly + (row as f32) * 9.0;
            self.fill_rounded_rect(lx0, ry, lx0 + 6.0, ry + 3.5, 1.0, C_CYAN, 0.95, clip);
            self.fill_rounded_rect(lx0 + 11.0, ry, lx1, ry + 3.5, 1.0, C_CYAN, 0.78, clip);
        }

        let rw = rect.width() as i16;
        let tx = rect.x0 + ((rw - 19) / 2).max(2);
        let ty = rect.y0 + ((rect.height() as i16 - 18) / 2).max(1) + 2;
        self.render_text(
            tx,
            ty,
            "LIST",
            &[5, 4, 5, 5],
            11,
            5,
            7,
            [236, 234, 226],
            [0, 0, 0],
            0xFFFF_FFFF,
            clip,
        );
    }

    /// 4× HD vector hardware LED toggle switch (`ON`/`OFF`, `VariPhrase` `V`, or `MFX`/`CHO`/`REV`).
    fn draw_hd_toggle_switch(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        on: bool,
        custom_label: Option<&str>,
        clip: Rect,
    ) {
        let s = SCALE as f32;
        let x0 = f32::from(x) * s + 3.0;
        let y0 = f32::from(y) * s + 3.0;
        let x1 = f32::from(x + w as i16) * s - 3.0;
        let y1 = f32::from(y + h as i16) * s - 3.0;
        let cx = (x0 + x1) * 0.5;

        self.fill_rounded_rect(x0 + 1.0, y0 + 3.0, x1 + 1.0, y1 + 4.0, 2.0, [0.0, 0.0, 0.0], 0.45, clip);
        let body = if on { C_TAB_ACTIVE } else { C_TAB_INACTIVE };
        let border = if on { C_HAIRLINE_HI } else { C_HAIRLINE };
        self.fill_rounded_rect(x0, y0, x1, y1, 2.0, body, 1.0, clip);
        self.stroke_rounded_rect(x0, y0, x1, y1, 2.0, 1.5, border, 0.95, clip);
        if on {
            self.fill_rounded_rect(x0 + 2.0, y0 + 1.5, x1 - 2.0, y0 + 4.0, 0.0, C_COBALT, 0.85, clip);
        }

        let led_w = 24.0;
        let led_y0 = y0 + 18.0;
        let led_y1 = led_y0 + 10.0;
        if on {
            self.fill_rounded_rect(cx - led_w - 6.0, led_y0 - 5.0, cx + led_w + 6.0, led_y1 + 5.0, 4.0, C_RED, 0.24, clip);
            self.fill_rounded_rect(cx - led_w, led_y0, cx + led_w, led_y1, 1.5, C_RED, 1.0, clip);
            self.fill_rounded_rect(cx - led_w + 6.0, led_y0 + 2.0, cx + led_w - 6.0, led_y0 + 5.0, 1.0, [255.0, 178.0, 154.0], 0.72, clip);
        } else {
            self.fill_rounded_rect(cx - led_w, led_y0, cx + led_w, led_y1, 1.5, [30.0, 18.0, 20.0], 1.0, clip);
            self.stroke_rounded_rect(cx - led_w, led_y0, cx + led_w, led_y1, 1.5, 1.0, C_HAIRLINE, 0.9, clip);
        }

        match custom_label {
            Some("V") => {
                let fg = if on { [255, 68, 34] } else { [94, 100, 114] };
                self.render_text(x + 11, y + 12, "V", &[10], 9, 14, 14, fg, [0, 0, 0], 0xFFFF_FFFF, clip);
            }
            Some(lbl) => {
                let fg = if on { [236, 234, 226] } else { [126, 134, 148] };
                let lx = x + ((w as i16 - 21) / 2).max(4);
                self.render_text(lx, y + 16, lbl, &[7, 7, 7], 12, 6, 9, fg, [0, 0, 0], 0xFFFF_FFFF, clip);
            }
            None => {
                let label = if on { "ON" } else { "OFF" };
                let fg = if on { [236, 234, 226] } else { [94, 100, 114] };
                let lx = if on { x + 9 } else { x + 7 };
                self.render_text(
                    lx,
                    y + 16,
                    label,
                    if on { &[7, 7] } else { &[6, 6, 6] },
                    12,
                    6,
                    9,
                    fg,
                    [0, 0, 0],
                    0xFFFF_FFFF,
                    clip,
                );
            }
        }
    }

    /// Exact `01 // HD V-SYNTH` `EDITED` status badge: `#101217` + `#282D38` (or Amber when edited).
    fn draw_hd_edited_badge(&mut self, x: i16, y: i16, w: u16, h: u16, lit: bool, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(x) * s + 1.0;
        let y0 = f32::from(y) * s + 1.0;
        let x1 = f32::from(x + w as i16) * s - 1.0;
        let y1 = f32::from(y + h as i16) * s - 1.0;

        let fill = if lit { C_AMBER } else { [16.0, 18.0, 23.0] };
        let border = if lit { C_AMBER } else { C_HAIRLINE };
        let fg = if lit { [9, 10, 13] } else { [94, 100, 114] };

        self.fill_rounded_rect(x0, y0, x1, y1, 1.0, fill, 1.0, clip);
        self.stroke_rounded_rect(x0, y0, x1, y1, 1.0, 1.3, border, 0.92, clip);
        self.render_text(
            x + 4,
            y + 3,
            "EDITED",
            &[5, 5, 3, 5, 5, 5],
            11,
            5,
            7,
            fg,
            [0, 0, 0],
            0xFFFF_FFFF,
            clip,
        );
    }

    fn draw_hd_mini_keyboard(&mut self, x: i16, y: i16, w: u16, h: u16, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(x) * s + 1.0;
        let y0 = f32::from(y) * s + 2.0;
        let x1 = f32::from(x + w as i16) * s - 1.0;
        let y1 = f32::from(y + h as i16) * s - 2.0;

        self.fill_rounded_rect(x0, y0, x1, y1, 1.0, [18.0, 21.0, 28.0], 1.0, clip);
        self.stroke_rounded_rect(x0, y0, x1, y1, 1.0, 1.2, C_HAIRLINE, 0.95, clip);

        let kw = (x1 - x0 - 4.0) / 7.0;
        for i in 0..7 {
            let kx0 = x0 + 2.0 + (i as f32) * kw + 0.8;
            let kx1 = kx0 + kw - 1.6;
            self.fill_rounded_rect(kx0, y0 + 2.0, kx1, y1 - 2.0, 0.5, C_INK_BONE, 0.90, clip);
        }
        for idx in [0usize, 1, 3, 4, 5] {
            let bx = x0 + 2.0 + ((idx + 1) as f32) * kw;
            self.fill_rounded_rect(
                bx - kw * 0.34,
                y0 + 2.0,
                bx + kw * 0.34,
                y0 + (y1 - y0) * 0.60,
                0.5,
                C_VOID,
                1.0,
                clip,
            );
        }
    }

    /// 4× HD vector `TimeTrip` / D-Beam / Arpeggiator status pills (`#12151C` + `#282D38` + glowing square LED).
    fn draw_hd_controller_pill(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        id: u16,
        rgba: &[u8],
        clip: Rect,
    ) {
        let s = SCALE as f32;
        let x0 = f32::from(x) * s + 1.0;
        let y0 = f32::from(y) * s + 1.0;
        let x1 = f32::from(x + w as i16) * s - 1.0;
        let y1 = f32::from(y + h as i16) * s - 1.0;

        self.fill_rounded_rect(x0, y0, x1, y1, 1.0, [18.0, 21.0, 28.0], 1.0, clip);
        self.stroke_rounded_rect(x0, y0, x1, y1, 1.0, 1.2, C_HAIRLINE, 0.95, clip);

        let mut led = [43.0, 48.0, 60.0];
        let wi = usize::from(w);
        for py in 2..usize::from(h).saturating_sub(2) {
            for px in 1..9.min(wi) {
                let i = (py * wi + px) * 4;
                if rgba[i + 3] > 0 {
                    let c = [rgba[i], rgba[i + 1], rgba[i + 2]];
                    if is_red_hue(c) {
                        led = C_RED;
                    } else if is_mint_hue(c) {
                        led = C_MINT;
                    } else if is_cobalt_hue(c) {
                        led = C_CYAN;
                    }
                }
            }
        }
        // Crisp 6×6 square glowing LED matching `.ctrl-led` in styles.css!
        let lcx = x0 + 16.0;
        let lcy = (y0 + y1) * 0.5;
        self.fill_circle(lcx, lcy, 9.0, led, 0.22, clip);
        self.fill_rounded_rect(lcx - 5.0, lcy - 5.0, lcx + 5.0, lcy + 5.0, 1.5, led, 0.98, clip);

        let label = match id {
            2101 | 2102 => "TT",
            2103 | 2104 => "DB",
            _ => "ARP",
        };
        self.render_text(
            x + 10,
            y + 3,
            label,
            &[5, 5, 5],
            11,
            5,
            7,
            [158, 164, 176],
            [0, 0, 0],
            0xFFFF_FFFF,
            clip,
        );
    }

    /// Exact `01 // HD V-SYNTH` rotary encoder dial (`design/app.js` lines 703–716):
    /// `#090B0F` well, `#242934` track, `#FF4422` (encoder) or `#00E5A3` (non-encoder) active arc,
    /// `#151922` cap with `#323846` ring, `#ECEAE2` bone needle + colored center dot!
    fn draw_hd_knob(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        angle_norm: f32,
        has_encoder: bool,
        clip: Rect,
    ) {
        let s = SCALE as f32;
        let cx = (f32::from(x) + f32::from(w) * 0.5) * s;
        let cy = (f32::from(y) + f32::from(h) * 0.5) * s;
        let radius = (f32::from(w.min(h)) * 0.5 * s - 1.5).max(12.0);
        let accent = if has_encoder { C_RED } else { C_MINT };

        let start_ang = 135.0_f32.to_radians();
        let sweep = 270.0_f32.to_radians();
        let val_ang = start_ang + angle_norm.clamp(0.0, 1.0) * sweep;

        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32).max(0);
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32).max(0);
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32).min(self.w as i32);
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32).min(self.h as i32);

        let pad = (radius + 4.0).ceil() as i32;
        let x0 = (cx as i32 - pad).max(clip_x0);
        let x1 = (cx as i32 + pad).min(clip_x1);
        let y0 = (cy as i32 - pad).max(clip_y0);
        let y1 = (cy as i32 + pad).min(clip_y1);
        if x1 > x0 && y1 > y0 {
            self.mark_dirty(x0 as usize, y0 as usize, x1 as usize, y1 as usize);
        }

        let outer_r = radius;
        let cap_r = radius * 0.58;
        let track_r = radius * 0.84;
        let track_half = (radius * 0.12).max(2.1);
        let pin_r = (radius * 0.13).max(2.4);

        let nx_dir = val_ang.cos();
        let ny_dir = val_ang.sin();

        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > outer_r + 2.0 {
                    continue;
                }

                // 1. `#090B0F` well + `#252A35` rim
                let well_cov = (outer_r - dist + 0.5).clamp(0.0, 1.0);
                if well_cov > 0.0 {
                    let is_rim = (outer_r - dist).abs() < 1.2;
                    let col = if is_rim { [37.0, 42.0, 53.0] } else { C_DIAL_WELL };
                    self.blend_px(px as usize, py as usize, col, well_cov);
                }

                // 2. 270-degree track arc (`#242934` bg, `#FF4422` or `#00E5A3` active)
                let ring_dist = (dist - track_r).abs();
                let ring_cov = (track_half - ring_dist + 0.5).clamp(0.0, 1.0);
                if ring_cov > 0.0 {
                    let mut ang = dy.atan2(dx);
                    if ang < 0.0 {
                        ang += std::f32::consts::TAU;
                    }
                    let mut rel = ang - start_ang;
                    if rel < 0.0 {
                        rel += std::f32::consts::TAU;
                    }
                    if rel <= sweep {
                        let active = rel <= (angle_norm.clamp(0.0, 1.0) * sweep + 0.05);
                        let col = if active { accent } else { C_DIAL_TRACK };
                        self.blend_px(px as usize, py as usize, col, ring_cov * 0.98);
                    }
                }

                // 3. `#151922` center cap + `#323846` ring
                let cap_cov = (cap_r - dist + 0.5).clamp(0.0, 1.0);
                if cap_cov > 0.0 {
                    let is_ring = (cap_r - dist).abs() < 1.3;
                    let cap_col = if is_ring { [50.0, 56.0, 70.0] } else { C_ELEVATED };
                    self.blend_px(px as usize, py as usize, cap_col, cap_cov);
                }

                // 4. `#ECEAE2` bone needle
                let proj = dx * nx_dir + dy * ny_dir;
                if proj >= 0.0 && proj <= radius * 0.74 {
                    let perp = (dx * (-ny_dir) + dy * nx_dir).abs();
                    let needle_cov = (1.65 - perp).clamp(0.0, 1.0);
                    if needle_cov > 0.0 {
                        self.blend_px(px as usize, py as usize, C_INK_BONE, needle_cov);
                    }
                }

                // 5. Colored accent center pin
                let pin_cov = (pin_r - dist + 0.5).clamp(0.0, 1.0);
                if pin_cov > 0.0 {
                    self.blend_px(px as usize, py as usize, accent, pin_cov);
                }
            }
        }
    }

    /// Exact `01 // HD V-SYNTH` vertical ADSR fader (`design/styles.css` lines 1630–1666):
    /// `#07090C` track, `#3A4150` 1px crisp border, translucent Mint fill, Bone White `#ECEAE2` thumb!
    fn draw_hd_fader(&mut self, x: i16, y: i16, w: u16, h: u16, level_norm: f32, clip: Rect) {
        let s = SCALE as f32;
        let x0 = f32::from(x) * s + 6.0;
        let y0 = f32::from(y) * s + 2.0;
        let x1 = f32::from(x + w as i16) * s - 6.0;
        let y1 = f32::from(y + h as i16) * s - 2.0;

        self.fill_rounded_rect(x0, y0, x1, y1, 0.0, C_WELL_DARK, 1.0, clip);
        self.stroke_rounded_rect(x0, y0, x1, y1, 0.0, 1.4, C_HAIRLINE_HI, 0.95, clip);

        let track_top = y0 + 6.0;
        let track_bot = y1 - 4.0;
        let thumb_y = lerp(track_bot, track_top, level_norm.clamp(0.0, 1.0));

        // Translucent Mint fill (`rgba(0, 229, 163, 0.30)`) + crisp `#00E5A3` top level edge
        if track_bot > thumb_y + 1.0 {
            self.fill_rounded_rect(x0 + 2.0, thumb_y, x1 - 2.0, y1 - 2.0, 0.0, C_MINT, 0.30, clip);
            self.fill_rounded_rect(x0 + 2.0, thumb_y, x1 - 2.0, thumb_y + 2.0, 0.0, C_MINT, 0.90, clip);
        }

        // Crisp Bone White `#ECEAE2` horizontal thumb bar with `#050608` hairline
        let cap_h = 5.5;
        let cap_x0 = x0 - 4.0;
        let cap_x1 = x1 + 4.0;
        self.fill_rounded_rect(cap_x0, thumb_y - cap_h, cap_x1, thumb_y + cap_h, 0.5, C_INK_BONE, 1.0, clip);
        self.stroke_rounded_rect(cap_x0, thumb_y - cap_h, cap_x1, thumb_y + cap_h, 0.5, 1.2, [5.0, 6.0, 8.0], 0.95, clip);
    }

    fn fill_rounded_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        col: [f32; 3],
        alpha: f32,
        clip: Rect,
    ) {
        if x1 <= x0 || y1 <= y0 || alpha <= 0.0 {
            return;
        }
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let r = radius.min(hw).min(hh);

        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32).max(0);
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32).max(0);
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32).min(self.w as i32);
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32).min(self.h as i32);

        let ix0 = (x0.floor() as i32 - 1).max(clip_x0);
        let ix1 = (x1.ceil() as i32 + 1).min(clip_x1);
        let iy0 = (y0.floor() as i32 - 1).max(clip_y0);
        let iy1 = (y1.ceil() as i32 + 1).min(clip_y1);
        if ix1 <= ix0 || iy1 <= iy0 {
            return;
        }
        self.mark_dirty(ix0 as usize, iy0 as usize, ix1 as usize, iy1 as usize);

        // Guaranteed interior where SDF coverage is strictly 1.0: fast scanline fill/blend without sqrt!
        let in_x0 = ((x0 + r + 1.0).ceil() as i32).clamp(ix0, ix1);
        let in_x1 = ((x1 - r - 1.0).floor() as i32).clamp(in_x0, ix1);
        let in_y0 = ((y0 + r + 1.0).ceil() as i32).clamp(iy0, iy1);
        let in_y1 = ((y1 - r - 1.0).floor() as i32).clamp(in_y0, iy1);
        let opaque = alpha >= 0.999;
        let solid = [clamp_u8(col[0]), clamp_u8(col[1]), clamp_u8(col[2])];

        for py in iy0..iy1 {
            let dy = (py as f32 + 0.5 - cy).abs();
            let in_y = py >= in_y0 && py < in_y1;
            if in_y && in_x1 > in_x0 {
                // Left edge strip
                for px in ix0..in_x0 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let d = sdf_rounded_box(dx, dy, hw, hh, r);
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(px as usize, py as usize, col, cov * alpha);
                    }
                }
                // Fast interior scanline
                let row_off = py as usize * self.w;
                if opaque {
                    for px in in_x0 as usize..in_x1 as usize {
                        let idx = (row_off + px) * 3;
                        self.rgb[idx] = solid[0];
                        self.rgb[idx + 1] = solid[1];
                        self.rgb[idx + 2] = solid[2];
                    }
                } else {
                    let inv = 1.0 - alpha;
                    let cr = col[0] * alpha;
                    let cg = col[1] * alpha;
                    let cb = col[2] * alpha;
                    for px in in_x0 as usize..in_x1 as usize {
                        let idx = (row_off + px) * 3;
                        self.rgb[idx] = clamp_u8(f32::from(self.rgb[idx]) * inv + cr);
                        self.rgb[idx + 1] = clamp_u8(f32::from(self.rgb[idx + 1]) * inv + cg);
                        self.rgb[idx + 2] = clamp_u8(f32::from(self.rgb[idx + 2]) * inv + cb);
                    }
                }
                // Right edge strip
                for px in in_x1..ix1 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let d = sdf_rounded_box(dx, dy, hw, hh, r);
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(px as usize, py as usize, col, cov * alpha);
                    }
                }
            } else {
                for px in ix0..ix1 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let d = sdf_rounded_box(dx, dy, hw, hh, r);
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(px as usize, py as usize, col, cov * alpha);
                    }
                }
            }
        }
    }

    fn stroke_rounded_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        stroke_w: f32,
        col: [f32; 3],
        alpha: f32,
        clip: Rect,
    ) {
        if x1 <= x0 || y1 <= y0 || alpha <= 0.0 {
            return;
        }
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let r = radius.min(hw).min(hh);
        let half_s = stroke_w * 0.5;

        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32).max(0);
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32).max(0);
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32).min(self.w as i32);
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32).min(self.h as i32);

        let ix0 = (x0.floor() as i32 - 2).max(clip_x0);
        let ix1 = (x1.ceil() as i32 + 2).min(clip_x1);
        let iy0 = (y0.floor() as i32 - 2).max(clip_y0);
        let iy1 = (y1.ceil() as i32 + 2).min(clip_y1);
        if ix1 <= ix0 || iy1 <= iy0 {
            return;
        }
        self.mark_dirty(ix0 as usize, iy0 as usize, ix1 as usize, iy1 as usize);

        // Skip the hollow interior completely (up to 98% fewer SDF evaluations on large cards!).
        let margin = r + half_s + 2.0;
        let hol_x0 = ((x0 + margin).ceil() as i32).clamp(ix0, ix1);
        let hol_x1 = ((x1 - margin).floor() as i32).clamp(hol_x0, ix1);
        let hol_y0 = ((y0 + margin).ceil() as i32).clamp(iy0, iy1);
        let hol_y1 = ((y1 - margin).floor() as i32).clamp(hol_y0, iy1);

        for py in iy0..iy1 {
            let dy = (py as f32 + 0.5 - cy).abs();
            if py >= hol_y0 && py < hol_y1 && hol_x1 > hol_x0 {
                for px in ix0..hol_x0 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let d = sdf_rounded_box(dx, dy, hw, hh, r).abs();
                    let cov = (half_s + 0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(px as usize, py as usize, col, cov * alpha);
                    }
                }
                for px in hol_x1..ix1 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let d = sdf_rounded_box(dx, dy, hw, hh, r).abs();
                    let cov = (half_s + 0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(px as usize, py as usize, col, cov * alpha);
                    }
                }
            } else {
                for px in ix0..ix1 {
                    let dx = (px as f32 + 0.5 - cx).abs();
                    let d = sdf_rounded_box(dx, dy, hw, hh, r).abs();
                    let cov = (half_s + 0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(px as usize, py as usize, col, cov * alpha);
                    }
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, col: [f32; 3], alpha: f32, clip: Rect) {
        let clip_x0 = (i32::from(clip.x0).max(0) * SCALE as i32).max(0);
        let clip_y0 = (i32::from(clip.y0).max(0) * SCALE as i32).max(0);
        let clip_x1 = ((i32::from(clip.x1) + 1).clamp(0, LCD_W as i32) * SCALE as i32).min(self.w as i32);
        let clip_y1 = ((i32::from(clip.y1) + 1).clamp(0, LCD_H as i32) * SCALE as i32).min(self.h as i32);

        let ix0 = ((cx - radius - 1.0).floor() as i32).max(clip_x0);
        let ix1 = ((cx + radius + 1.0).ceil() as i32).min(clip_x1);
        let iy0 = ((cy - radius - 1.0).floor() as i32).max(clip_y0);
        let iy1 = ((cy + radius + 1.0).ceil() as i32).min(clip_y1);
        if ix1 <= ix0 || iy1 <= iy0 {
            return;
        }
        self.mark_dirty(ix0 as usize, iy0 as usize, ix1 as usize, iy1 as usize);

        for py in iy0..iy1 {
            let dy = py as f32 + 0.5 - cy;
            for px in ix0..ix1 {
                let dx = px as f32 + 0.5 - cx;
                let d = (dx * dx + dy * dy).sqrt() - radius;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(px as usize, py as usize, col, cov * alpha);
                }
            }
        }
    }

    fn sample_avg_lum(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        let x0 = (x as i32).clamp(0, self.w as i32 - 1) as usize;
        let y0 = (y as i32).clamp(0, self.h as i32 - 1) as usize;
        let x1 = ((x + w) as i32).clamp(x0 as i32 + 1, self.w as i32) as usize;
        let y1 = ((y + h) as i32).clamp(y0 as i32 + 1, self.h as i32) as usize;
        let step_x = ((x1 - x0) / 6).max(1);
        let step_y = ((y1 - y0) / 4).max(1);
        let mut sum = 0.0f32;
        let mut n = 0u32;
        let mut py = y0;
        while py < y1 {
            let mut px = x0;
            while px < x1 {
                let idx = (py * self.w + px) * 3;
                sum += 0.299 * f32::from(self.rgb[idx])
                    + 0.587 * f32::from(self.rgb[idx + 1])
                    + 0.114 * f32::from(self.rgb[idx + 2]);
                n += 1;
                px += step_x;
            }
            py += step_y;
        }
        if n == 0 { 20.0 } else { sum / n as f32 }
    }

    #[inline]
    fn blend_px(&mut self, x: usize, y: usize, col: [f32; 3], alpha: f32) {
        let idx = (y * self.w + x) * 3;
        let inv = 1.0 - alpha;
        self.rgb[idx] = clamp_u8(f32::from(self.rgb[idx]) * inv + col[0] * alpha);
        self.rgb[idx + 1] = clamp_u8(f32::from(self.rgb[idx + 1]) * inv + col[1] * alpha);
        self.rgb[idx + 2] = clamp_u8(f32::from(self.rgb[idx + 2]) * inv + col[2] * alpha);
    }

    /// Render a batch of newly intercepted SH-4 OS draw commands incrementally on top of the
    /// existing canvas state (for live 30–60 fps rendering without replaying full screen history).
    pub fn render_incremental(&mut self, cmds: &[DrawCmd]) {
        if cmds.is_empty() {
            return;
        }
        // Pre-scan the incoming batch for page clears and new encoder badges / page titles.
        for cmd in cmds {
            match cmd {
                DrawCmd::BevelBox { rect, .. } | DrawCmd::FillRect { rect, .. }
                    if rect.width() >= 318 && rect.height() >= 195 =>
                {
                    self.encoder_badges.clear();
                    self.recent_fills.clear();
                }
                DrawCmd::Bitmap { w, h, .. } if *w >= 280 && *h >= 160 => {
                    self.encoder_badges.clear();
                    self.recent_fills.clear();
                }
                DrawCmd::Text { x, y, text, raw_back, back_color, .. } => {
                    if *y <= 6 && *x <= 10 {
                        self.is_patch_play = text.contains("PATCH PLAY");
                    }
                    if (*raw_back as i32) >= 0 && is_red_hue(*back_color) {
                        let pos = (*x, *y);
                        if !self.encoder_badges.contains(&pos) {
                            self.encoder_badges.push(pos);
                        }
                    }
                }
                _ => {}
            }
        }
        for cmd in cmds {
            self.render_cmd(cmd);
        }
        // Keep `recent_fills` bounded across long sessions.
        if self.recent_fills.len() > 256 {
            let drain = self.recent_fills.len() - 128;
            self.recent_fills.drain(..drain);
        }
    }

    /// Seed the HD canvas from the current `320×240` `0x00RRGGBB` VRAM framebuffer (used when
    /// enabling HD mode mid-session or immediately after loading a cached boot snapshot, before
    /// the OS emits its next full-screen redraw).
    pub fn seed_from_vram(&mut self, vram_rgb: &[u32]) {
        if vram_rgb.len() < LCD_W * LCD_H {
            return;
        }
        let mut rgba = vec![0u8; LCD_W * LCD_H * 4];
        for (i, &px) in vram_rgb[..LCD_W * LCD_H].iter().enumerate() {
            let [_, r, g, b] = px.to_be_bytes();
            let o = i * 4;
            rgba[o] = r;
            rgba[o + 1] = g;
            rgba[o + 2] = b;
            rgba[o + 3] = 255;
        }
        self.draw_obsidian_backdrop(FULL_CLIP);
        self.blit_epx4x_themed(0, 0, LCD_W as u16, LCD_H as u16, &rgba, FULL_CLIP);
    }

    /// Copy the `1280×960` RGB framebuffer into a tightly packed `1280×960×4` RGBA slice.
    pub fn write_rgba(&self, out: &mut Vec<u8>) {
        let pixels = self.w * self.h;
        out.resize(pixels * 4, 255);
        for (src, dst) in self.rgb.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
            dst[0] = src[0];
            dst[1] = src[1];
            dst[2] = src[2];
            dst[3] = 255;
        }
    }

    /// Copy only the sub-rectangle `[x0, y0, x1, y1]` (exclusive) into both a packed sub-image
    /// `patch_out` (`(x1 - x0) * (y1 - y0) * 4`) and the corresponding region of a full-size
    /// `full_rgba` (`w * h * 4`) backing buffer.
    pub fn write_rgba_rect(&self, rect: [usize; 4], full_rgba: &mut Vec<u8>, patch_out: &mut Vec<u8>) {
        let [x0, y0, x1, y1] = rect;
        let full_len = self.w * self.h * 4;
        if full_rgba.len() != full_len {
            self.write_rgba(full_rgba);
        }
        let rw = x1.saturating_sub(x0);
        let rh = y1.saturating_sub(y0);
        patch_out.resize(rw * rh * 4, 255);
        if rw == 0 || rh == 0 {
            return;
        }
        for row in 0..rh {
            let py = y0 + row;
            let src_row = (py * self.w + x0) * 3;
            let dst_full = (py * self.w + x0) * 4;
            let dst_patch = row * rw * 4;
            let src_slice = &self.rgb[src_row..src_row + rw * 3];
            let full_slice = &mut full_rgba[dst_full..dst_full + rw * 4];
            let patch_slice = &mut patch_out[dst_patch..dst_patch + rw * 4];
            for i in 0..rw {
                let s = i * 3;
                let d = i * 4;
                let r = src_slice[s];
                let g = src_slice[s + 1];
                let b = src_slice[s + 2];
                full_slice[d] = r;
                full_slice[d + 1] = g;
                full_slice[d + 2] = b;
                full_slice[d + 3] = 255;
                patch_slice[d] = r;
                patch_slice[d + 1] = g;
                patch_slice[d + 2] = b;
                patch_slice[d + 3] = 255;
            }
        }
    }
}

/// Print a diagnostic summary of intercepted OS draw commands.
pub fn dump_commands(cmds: &[DrawCmd]) {
    let mut icons: HashMap<(Option<u16>, u16, u16, u8), usize> = HashMap::new();
    let mut texts = 0usize;
    let mut rects = 0usize;
    let mut bevels = 0usize;
    let mut lines = 0usize;
    let mut bmps = 0usize;

    eprintln!("=== HD DRAW COMMAND STREAM ({} commands) ===", cmds.len());
    for (i, cmd) in cmds.iter().enumerate() {
        match cmd {
            DrawCmd::FillRect { rect, color, raw_color, clip } => {
                rects += 1;
                if i < 60 {
                    eprintln!(
                        "  [{i:03}] FillRect ({},{})..({},{}) {}x{} rgb=#{:02x}{:02x}{:02x} raw={:08x} clip=({},{})..({},{})",
                        rect.x0, rect.y0, rect.x1, rect.y1, rect.width(), rect.height(),
                        color[0], color[1], color[2], raw_color,
                        clip.x0, clip.y0, clip.x1, clip.y1
                    );
                }
            }
            DrawCmd::FrameRect { rect, color, .. } => {
                rects += 1;
                if i < 60 {
                    eprintln!(
                        "  [{i:03}] FrameRect ({},{})..({},{}) rgb=#{:02x}{:02x}{:02x}",
                        rect.x0, rect.y0, rect.x1, rect.y1, color[0], color[1], color[2]
                    );
                }
            }
            DrawCmd::BevelBox { rect, border_w, raised, has_fill, bg_color, raw_bg, .. } => {
                bevels += 1;
                if i < 90 {
                    eprintln!(
                        "  [{i:03}] BevelBox ({},{})..({},{}) {}x{} bw={} raised={} fill={} bg=#{:02x}{:02x}{:02x} raw={:08x}",
                        rect.x0, rect.y0, rect.x1, rect.y1, rect.width(), rect.height(),
                        border_w, raised, has_fill, bg_color[0], bg_color[1], bg_color[2], raw_bg
                    );
                }
            }
            DrawCmd::PanelFrame { rect, border_w, raised, .. } => {
                bevels += 1;
                eprintln!(
                    "  [{i:03}] PanelFrame ({},{})..({},{}) bw={} raised={}",
                    rect.x0, rect.y0, rect.x1, rect.y1, border_w, raised
                );
            }
            DrawCmd::HLine { .. } | DrawCmd::VLine { .. } => {
                lines += 1;
            }
            DrawCmd::PutPixel { .. } => {}
            DrawCmd::Text { x, y, text, font_id, font_w, font_h, color, back_color, raw_back, .. } => {
                texts += 1;
                if texts <= 80 {
                    eprintln!(
                        "  [{i:03}] Text ({x},{y}) f={font_id}({font_w}x{font_h}) fg=#{:02x}{:02x}{:02x} bg=#{:02x}{:02x}{:02x}({:08x}) {:?}",
                        color[0], color[1], color[2], back_color[0], back_color[1], back_color[2], raw_back, text
                    );
                }
            }
            DrawCmd::Bitmap { x, y, w, h, bpp, icon_id, clip, .. } => {
                bmps += 1;
                *icons.entry((*icon_id, *w, *h, *bpp)).or_default() += 1;
                if *w >= 24 {
                    eprintln!(
                        "  [{i:03}] Bitmap ({x},{y}) {w}x{h} bpp={bpp} icon_id={icon_id:?} clip=({},{})..({},{})",
                        clip.x0, clip.y0, clip.x1, clip.y1
                    );
                }
            }
        }
    }
    eprintln!("=== SUMMARY: rects={rects} bevels={bevels} lines={lines} texts={texts} bmps={bmps} ===");
    let mut icon_list: Vec<_> = icons.into_iter().collect();
    icon_list.sort_by_key(|((id, w, h, _), _)| (*id, *w, *h));
    for ((id, w, h, bpp), count) in icon_list {
        eprintln!("  icon_id={id:?} size={w}x{h} bpp={bpp} count={count}");
    }
}

fn is_badge_lit(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).any(|px| px[3] > 0 && (is_red_hue([px[0], px[1], px[2]]) || is_amber_hue([px[0], px[1], px[2]])))
}

/// Single-stage AdvMAME2x / Scale2x (EPX) edge-directed 2× upscaler for arbitrary RGBA sprites.
fn scale2x_rgba(src: &[[u8; 4]], w: usize, h: usize) -> (Vec<[u8; 4]>, usize, usize) {
    let w2 = w * 2;
    let h2 = h * 2;
    let mut out = vec![[0u8; 4]; w2 * h2];
    for y in 0..h {
        let y_up = y.saturating_sub(1);
        let y_dn = (y + 1).min(h - 1);
        for x in 0..w {
            let x_l = x.saturating_sub(1);
            let x_r = (x + 1).min(w - 1);
            let e = src[y * w + x];
            let b = src[y_up * w + x];
            let h_px = src[y_dn * w + x];
            let d = src[y * w + x_l];
            let f = src[y * w + x_r];

            let (p0, p1, p2, p3) = if b != h_px && d != f {
                (
                    if d == b { d } else { e },
                    if b == f { f } else { e },
                    if d == h_px { d } else { e },
                    if h_px == f { f } else { e },
                )
            } else {
                (e, e, e, e)
            };

            let r0 = (y * 2) * w2 + (x * 2);
            let r1 = r0 + w2;
            out[r0] = p0;
            out[r0 + 1] = p1;
            out[r1] = p2;
            out[r1 + 1] = p3;
        }
    }
    (out, w2, h2)
}

fn detect_knob_angle(w: u16, h: u16, rgba: &[u8]) -> f32 {
    let wi = usize::from(w);
    let hi = usize::from(h);
    let cx = wi as f32 * 0.5;
    let cy = hi as f32 * 0.5;
    let max_r = (wi.min(hi) as f32) * 0.36;
    let mut sum_x = 0.0f32;
    let mut sum_y = 0.0f32;
    let mut weight = 0.0f32;
    for y in 0..hi {
        let dy = y as f32 + 0.5 - cy;
        for x in 0..wi {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < 1.5 || dist > max_r {
                continue;
            }
            let i = (y * wi + x) * 4;
            if rgba[i + 3] > 0 {
                let l = lum([rgba[i], rgba[i + 1], rgba[i + 2]]);
                if l > 180.0 {
                    let wt = (l - 170.0) * dist;
                    sum_x += dx * wt;
                    sum_y += dy * wt;
                    weight += wt;
                }
            }
        }
    }
    if weight <= 0.0 {
        return 0.5;
    }
    let mut ang = sum_y.atan2(sum_x);
    if ang < 0.0 {
        ang += std::f32::consts::TAU;
    }
    let start_ang = 135.0_f32.to_radians();
    let sweep = 270.0_f32.to_radians();
    let mut rel = ang - start_ang;
    if rel < 0.0 {
        rel += std::f32::consts::TAU;
    }
    (rel / sweep).clamp(0.0, 1.0)
}

fn detect_fader_level(w: u16, h: u16, rgba: &[u8]) -> f32 {
    let wi = usize::from(w);
    let hi = usize::from(h);
    let mut best_y = hi / 2;
    let mut best_score = -1.0f32;
    for y in 2..hi.saturating_sub(2) {
        let mut row_bright = 0.0f32;
        for x in 2..wi.saturating_sub(2) {
            let i = (y * wi + x) * 4;
            if rgba[i + 3] > 0 {
                row_bright += lum([rgba[i], rgba[i + 1], rgba[i + 2]]);
            }
        }
        if row_bright > best_score {
            best_score = row_bright;
            best_y = y;
        }
    }
    let norm_from_top = ((best_y as f32) - 4.0) / ((hi as f32) - 9.0);
    (1.0 - norm_from_top).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// Semantic color mapping (Roland V-Synth XT RGB -> exact `01 // HD V-SYNTH`)
// ---------------------------------------------------------------------------

#[inline]
fn lum(c: [u8; 3]) -> f32 {
    0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2])
}

#[inline]
fn sat(c: [u8; 3]) -> u8 {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    mx - mn
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuBtnState {
    Normal,
    Open,
    Disabled,
}

#[inline]
fn is_cobalt_hue(c: [u8; 3]) -> bool {
    i16::from(c[2]) > i16::from(c[0]) + 35 && i16::from(c[2]) > i16::from(c[1]) + 10
}

/// True saturated Cobalt highlight (`#0000ff`, `#2222ff`, `#0044ff`), excluding dark navy `#002255`.
#[inline]
fn is_bright_cobalt(c: [u8; 3]) -> bool {
    c[2] >= 180 && c[0] < 95 && i16::from(c[2]) > i16::from(c[1]) + 40
}

#[inline]
fn is_red_hue(c: [u8; 3]) -> bool {
    i16::from(c[0]) > i16::from(c[1]) + 45 && i16::from(c[0]) > i16::from(c[2]) + 45
}

#[inline]
fn is_amber_hue(c: [u8; 3]) -> bool {
    c[0] >= 170 && c[1] >= 110 && i16::from(c[0]) > i16::from(c[2]) + 70 && i16::from(c[1]) > i16::from(c[2]) + 40
}

#[inline]
fn is_mint_hue(c: [u8; 3]) -> bool {
    (i16::from(c[1]) > i16::from(c[0]) + 22 && i16::from(c[2]) >= i16::from(c[0]) + 10)
        || (i16::from(c[1]) > i16::from(c[0]) + 30 && i16::from(c[1]) > i16::from(c[2]) + 15)
}

#[inline]
fn is_dark_teal_header(c: [u8; 3]) -> bool {
    is_mint_hue(c) && lum(c) < 115.0
}

/// Roland's active/selected selector button fill (`#bbffbb` / `#ccffdd`), distinct from
/// the muted sage panel backdrop (`#99bbaa`).
#[inline]
fn is_active_mint_tile(c: [u8; 3]) -> bool {
    c[1] >= 208 && i16::from(c[1]) >= i16::from(c[0]) + 30 && i16::from(c[1]) >= i16::from(c[2]) + 18
}

/// Map a Roland `FillRect`/`BevelBox` color to our exact `01 // HD V-SYNTH` dark-slate surface palette.
fn map_surface_color(c: [u8; 3], w: i32, h: i32, y0: i16) -> [f32; 3] {
    let l = lum(c);
    let s = sat(c);

    if y0 <= 2 && h <= 16 {
        return C_TOP_BAR;
    }

    if is_red_hue(c) {
        return if w * h <= 600 { C_RED } else { [48.0, 20.0, 22.0] };
    }

    if is_amber_hue(c) {
        return if w * h <= 900 { C_AMBER } else { [42.0, 34.0, 18.0] };
    }

    // Reserve vibrant Field Cobalt `#2B66FF` for true saturated selection rows (`PATCH List` row),
    // hero blocks (`001`, `117`), and primary action buttons (`OK`); all other blue-slate panels
    // and sidebar tabs map to `#12151D` / `#171B22` matching `01 // HD V-SYNTH`!
    if is_cobalt_hue(c) {
        if is_bright_cobalt(c) && w * h <= 4000 {
            return C_COBALT;
        }
        return if l < 115.0 { C_TAB_INACTIVE } else { C_MOD_BG };
    }

    if is_mint_hue(c) {
        if y0 >= 214 {
            return C_TAB_EXIT;
        }
        if l < 115.0 {
            return C_MOD_HEADER;
        }
        // All light mint Roland module bodies (`#99ddaa`) -> exact `#12151B` (`--mod-bg`)!
        return C_MOD_BG;
    }

    if s < 40 {
        if l < 28.0 {
            return C_WELL_DARK;
        }
        if l < 75.0 {
            return C_VOID;
        }
        if l < 145.0 {
            return C_MOD_HEADER;
        }
        if y0 >= 214 {
            return C_TAB_INACTIVE;
        }
        return C_MOD_BG;
    }

    // Tinted edit cards (e.g. `#6699aa` Waveform panel) -> `#12151B` Obsidian module card!
    C_MOD_BG
}

fn map_border_color(c: [u8; 3]) -> [f32; 3] {
    if is_red_hue(c) {
        C_RED
    } else if is_amber_hue(c) {
        C_AMBER
    } else if is_cobalt_hue(c) && lum(c) > 145.0 {
        C_COBALT
    } else if lum(c) > 160.0 {
        C_HAIRLINE_HI
    } else {
        C_HAIRLINE
    }
}

fn map_line_color(c: [u8; 3]) -> [f32; 3] {
    if is_red_hue(c) {
        C_RED
    } else if is_amber_hue(c) {
        C_AMBER
    } else if is_dark_teal_header(c) {
        C_HAIRLINE
    } else if is_mint_hue(c) {
        // Distinguish real neon-green curves/envelopes from sage panel background erase lines (#99bbaa).
        if sat(c) < 60 && lum(c) > 130.0 { C_MOD_BG } else { C_MINT }
    } else if is_cobalt_hue(c) {
        C_COBALT
    } else if lum(c) < 80.0 {
        C_HAIRLINE_HI
    } else {
        [108.0, 118.0, 136.0]
    }
}

fn map_text_color(c: [u8; 3], bg_lum: f32) -> [f32; 3] {
    let l = lum(c);
    let s = sat(c);

    if s > 50 {
        if is_amber_hue(c) {
            return if bg_lum > 145.0 { C_VOID } else { C_AMBER };
        }
        if is_red_hue(c) {
            return if bg_lum > 145.0 { [140.0, 20.0, 10.0] } else { C_RED };
        }
        if is_mint_hue(c) {
            return if bg_lum > 145.0 { C_VOID } else { C_MINT };
        }
        if is_cobalt_hue(c) {
            return if bg_lum > 145.0 { C_VOID } else { C_CYAN };
        }
    }

    if bg_lum > 145.0 {
        C_VOID
    } else if l > 180.0 {
        C_INK_WHITE
    } else if l > 75.0 {
        C_INK_MUTED
    } else {
        C_INK_BONE
    }
}

fn sample_rgba_themed(rgba: &[u8], w: usize, x: usize, y: usize) -> [f32; 4] {
    let i = (y * w + x) * 4;
    let a = f32::from(rgba[i + 3]) / 255.0;
    if a <= 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let c = [rgba[i], rgba[i + 1], rgba[i + 2]];
    let l = lum(c);
    let s = sat(c);

    let mapped = if is_red_hue(c) {
        // Keep bright red LEDs & highlights vibrant Signal Red, while dark crimson rackplates
        // (e.g. MFX faceplate) map to sleek studio anodized crimson.
        if c[0] >= 200 || l >= 82.0 { C_RED } else { [54.0, 18.0, 20.0] }
    } else if is_amber_hue(c) {
        C_AMBER
    } else if is_mint_hue(c) {
        if l > 175.0 && s < 95 {
            [22.0, 32.0, 34.0]
        } else if l < 105.0 {
            C_MOD_HEADER
        } else {
            C_MINT
        }
    } else if is_cobalt_hue(c) {
        if l < 100.0 {
            C_MOD_HEADER
        } else if l < 155.0 {
            C_TAB_ACTIVE
        } else {
            C_COBALT
        }
    } else if s < 30 {
        if l > 210.0 {
            C_INK_BONE
        } else if l > 130.0 {
            C_INK_SECONDARY
        } else if l > 65.0 {
            C_HAIRLINE_HI
        } else {
            C_WELL_DARK
        }
    } else {
        [f32::from(c[0]), f32::from(c[1]), f32::from(c[2])]
    };

    [mapped[0], mapped[1], mapped[2], a]
}

#[inline]
fn sdf_rounded_box(dx: f32, dy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = dx - (hw - r);
    let qy = dy - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn clamp_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}
