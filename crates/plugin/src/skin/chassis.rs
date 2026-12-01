//! The panel's chassis: the plate, the wells, the key slots and the printed labels, drawn once in
//! software at 1x and 2x (the essence `Chassis` is rendered once into an image the same way). The
//! keys, encoders, wheel and LEDs are sprites and stay in `assets/skin`.
//!
//! Everything is in logical px from the window's top-left and is scaled by the render's scale
//! factor, so the 2x image is drawn at 2x and not upscaled. Shapes are antialiased from their
//! signed distance; box shadows are a box-blur approximation of a gaussian of CSS's blur radius
//! (sigma = blur / 2); text is rasterised from the embedded Roboto Condensed Bold.
//!
//! The plate follows essence's recipe exactly: a vertical gradient from `#303033` to `#29292C`,
//! then a 256 px grain tile of white and black specks at alpha 0..9 from `juce::Random(0x5EED)`,
//! composited source-over in sRGB. [`plate_pixel`] is that recipe per device pixel.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    reason = "pixel coordinate arithmetic; the indices are small and in range"
)]

use std::sync::OnceLock;

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};

use super::assets::{Rgba, ROBOTO_CONDENSED_BOLD};
use super::layout::{DROPOUTS_TEXT, LATENCY_TEXT, SPEED_TEXT};

/// The panel in logical px.
pub const WIDTH: usize = 1040;
pub const HEIGHT: usize = 606;

/// The grain tile's side in logical px.
const TILE: usize = 256;
/// The plate's gradient ends, `#303033` at the top and `#29292C` at the bottom.
const PLATE_TOP: [f64; 3] = [48.0, 48.0, 51.0];
const PLATE_BOTTOM: [f64; 3] = [41.0, 41.0, 44.0];

/// The screen and status wells' fill, the key slots' fill (`#060607`).
const WELL: [f32; 3] = [6.0, 6.0, 7.0];
/// The status strip's fill in the reference (`#080606`).
const STATUS_FILL: [f32; 3] = [8.0, 6.0, 6.0];
/// The status strip's corner radius. The reference has 4 px; essence's well is 14.
const STATUS_RADIUS: f64 = 4.0;
const WELL_RADIUS: f64 = 14.0;
const SLOT_RADIUS: f64 = 6.0;

const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
const BLACK: [f32; 3] = [0.0, 0.0, 0.0];

/// Printed label ink, encoder badge ring and digits, status labels, the panic label and outline.
const PRINT: [f32; 3] = [237.0, 237.0, 232.0];
const BADGE_RING: [f32; 3] = [217.0, 217.0, 212.0];
const STATUS_LABEL: [f32; 3] = [169.0, 167.0, 160.0];
const PANIC_LABEL: [f32; 3] = [255.0, 106.0, 85.0];
const PANIC_OUTLINE: [f32; 3] = [224.0, 54.0, 42.0];

/// Roboto Condensed's line metrics are used for the baselines. A printed label is 10 px in a 12 px
/// line, five of them stacked above each key's slot, 5 px apart.
/// Text coverage is raised to this power: browsers' text is heavier than the plain area coverage.
const TEXT_GAMMA: f32 = 0.55;
const LABEL_SIZE: f32 = 10.0;
const LABEL_LINE: f32 = 12.0;
const LABEL_SPACING: f32 = 0.5;
const BADGE_SIZE: f32 = 9.0;
const STATUS_SIZE: f32 = 9.0;
const STATUS_SPACING: f32 = 1.08;
/// Baseline of the status labels (the reference's ink bottom at 571).
const STATUS_BASELINE: f64 = 572.0;

/// A deterministic copy of `juce::Random`: a 48-bit linear congruential generator.
struct JuceRandom {
    seed: u64,
}

impl JuceRandom {
    const MASK: u64 = (1 << 48) - 1;

    const fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// `juce::Random::nextInt()`: the next 32 bits as a signed value.
    fn next_int(&mut self) -> i32 {
        self.seed = (self.seed.wrapping_mul(0x5_DEEC_E66D).wrapping_add(11)) & Self::MASK;
        (self.seed >> 16) as u32 as i32
    }

    fn next_bool(&mut self) -> bool {
        self.next_int() & 0x4000_0000 != 0
    }

    /// `juce::Random::nextInt(max)`: a value in `0..max`.
    fn next_int_max(&mut self, max: u32) -> u32 {
        ((u64::from(self.next_int() as u32) * u64::from(max)) >> 32) as u32
    }
}

/// One grain cell: a level (0 or 255) and an alpha (0..=9, out of 255).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grain {
    pub level: u8,
    pub alpha: u8,
}

/// The 256 x 256 grain tile, row-major, from `juce::Random(0x5EED)`: the level first, then the
/// alpha, for each pixel.
#[must_use]
pub fn grain_tile() -> &'static [Grain] {
    static TILE_CELLS: OnceLock<Vec<Grain>> = OnceLock::new();
    TILE_CELLS.get_or_init(|| {
        let mut random = JuceRandom::new(0x5EED);
        (0..TILE * TILE)
            .map(|_| {
                let level = if random.next_bool() { 255 } else { 0 };
                let alpha = random.next_int_max(10) as u8;
                Grain { level, alpha }
            })
            .collect()
    })
}

/// The plate's colour at device pixel `(x, y)` of the render at `scale`.
#[must_use]
pub fn plate_pixel(x: usize, y: usize, scale: usize) -> [u8; 3] {
    let height = (HEIGHT * scale) as f64;
    let t = y as f64 / (height - 1.0);
    let grain = grain_tile()[((y / scale) % TILE) * TILE + (x / scale) % TILE];
    let a = f64::from(grain.alpha) / 255.0;
    let level = f64::from(grain.level);
    let mut out = [0u8; 3];
    for c in 0..3 {
        let gradient = PLATE_TOP[c] + (PLATE_BOTTOM[c] - PLATE_TOP[c]) * t;
        let v = gradient * (1.0 - a) + level * a;
        out[c] = v.round_ties_even().clamp(0.0, 255.0) as u8;
    }
    out
}

/// The chassis at 1x, rendered once per process.
#[must_use]
pub fn image(scale: usize) -> &'static Rgba {
    static X1: OnceLock<Rgba> = OnceLock::new();
    static X2: OnceLock<Rgba> = OnceLock::new();
    match scale {
        1 => X1.get_or_init(|| render(1)),
        _ => X2.get_or_init(|| render(2)),
    }
}

/// Render the chassis at `scale` (1 or 2).
#[must_use]
pub fn render(scale: usize) -> Rgba {
    let font = FontRef::try_from_slice(ROBOTO_CONDENSED_BOLD).expect("the embedded Roboto Condensed Bold parses");
    let mut canvas = Canvas::new(scale);
    canvas.plate();
    draw_wells(&mut canvas);
    draw_slots(&mut canvas);
    draw_labels(&mut canvas, &font);
    draw_badges(&mut canvas, &font);
    canvas.into_rgba()
}

/// An axis-aligned rounded rect in logical px.
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

const fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

/// A rounded rect in device px, for coverage tests.
#[derive(Clone, Copy)]
struct Shape {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: f64,
}

impl Shape {
    /// Antialiased coverage of the pixel centred at `(px, py)`, from the signed distance.
    fn cover(&self, px: f64, py: f64) -> f32 {
        let r = self.r.clamp(0.0, (self.w / 2.0).min(self.h / 2.0));
        let cx = self.x + self.w / 2.0;
        let cy = self.y + self.h / 2.0;
        let qx = (px - cx).abs() - (self.w / 2.0 - r);
        let qy = (py - cy).abs() - (self.h / 2.0 - r);
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let inside = qx.max(qy).min(0.0);
        let distance = outside + inside - r;
        (0.5 - distance).clamp(0.0, 1.0) as f32
    }

    fn offset(self, dx: f64, dy: f64) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }

    /// Grown by `d` on every side (shrunk for negative `d`); the corner radius follows.
    fn grow(self, d: f64) -> Self {
        Self { x: self.x - d, y: self.y - d, w: self.w + 2.0 * d, h: self.h + 2.0 * d, r: (self.r + d).max(0.0) }
    }

    /// Pixel-index bounds `(x0, y0, x1, y1)`, half open, of the shape grown by `pad`.
    fn bounds(&self, pad: f64) -> (i64, i64, i64, i64) {
        (
            (self.x - pad).floor() as i64,
            (self.y - pad).floor() as i64,
            (self.x + self.w + pad).ceil() as i64,
            (self.y + self.h + pad).ceil() as i64,
        )
    }
}

/// A single-channel coverage buffer over a pixel rectangle of the canvas (which may extend past
/// the canvas; only the painted part is kept).
struct Mask {
    x0: i64,
    y0: i64,
    w: usize,
    h: usize,
    a: Vec<f32>,
}

impl Mask {
    fn new(bounds: (i64, i64, i64, i64)) -> Self {
        let (x0, y0, x1, y1) = bounds;
        let (w, h) = ((x1 - x0).max(0) as usize, (y1 - y0).max(0) as usize);
        Self { x0, y0, w, h, a: vec![0.0; w * h] }
    }

    fn fill_with(&mut self, f: impl Fn(f64, f64) -> f32) {
        for j in 0..self.h {
            for i in 0..self.w {
                let px = (self.x0 + i as i64) as f64 + 0.5;
                let py = (self.y0 + j as i64) as f64 + 0.5;
                self.a[j * self.w + i] = f(px, py);
            }
        }
    }

    /// Box blur, three passes: the CSS approximation of a gaussian with this sigma.
    fn blur(&mut self, sigma: f64) {
        if sigma <= 0.0 {
            return;
        }
        let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
        let radius = ((ideal - 1.0) / 2.0).round() as usize;
        if radius == 0 {
            return;
        }
        for _ in 0..3 {
            box_pass(&mut self.a, self.w, self.h, radius, true);
            box_pass(&mut self.a, self.w, self.h, radius, false);
        }
    }
}

/// One box blur pass of half-width `r` along rows (`horizontal`) or columns, zero outside.
fn box_pass(a: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    if len == 0 {
        return;
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut line = vec![0.0f32; len];
    let mut out = vec![0.0f32; len];
    for k in 0..lines {
        let index = |i: usize| if horizontal { k * w + i } else { i * w + k };
        for (i, v) in line.iter_mut().enumerate() {
            *v = a[index(i)];
        }
        let mut sum: f32 = line[..=r.min(len - 1)].iter().sum();
        for (x, o) in out.iter_mut().enumerate() {
            *o = sum * norm;
            if x + r + 1 < len {
                sum += line[x + r + 1];
            }
            if x >= r {
                sum -= line[x - r];
            }
        }
        for (i, v) in out.iter().enumerate() {
            a[index(i)] = *v;
        }
    }
}

/// The canvas: opaque RGB in 0..255 floats (exact for the plate, rounded on output).
struct Canvas {
    width: usize,
    height: usize,
    scale: f64,
    px: Vec<[f32; 3]>,
}

impl Canvas {
    fn new(scale: usize) -> Self {
        let (width, height) = (WIDTH * scale, HEIGHT * scale);
        Self { width, height, scale: scale as f64, px: vec![[0.0; 3]; width * height] }
    }

    /// The essence plate, pixel by pixel.
    fn plate(&mut self) {
        let scale = self.scale as usize;
        for y in 0..self.height {
            for x in 0..self.width {
                let [r, g, b] = plate_pixel(x, y, scale);
                self.px[y * self.width + x] = [f32::from(r), f32::from(g), f32::from(b)];
            }
        }
    }

    fn blend(&mut self, x: i64, y: i64, rgb: [f32; 3], alpha: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height || alpha <= 0.0 {
            return;
        }
        let p = &mut self.px[y as usize * self.width + x as usize];
        for (dst, src) in p.iter_mut().zip(rgb) {
            *dst += (src - *dst) * alpha;
        }
    }

    /// The rounded rect `r` (logical) in device px.
    fn shape(&self, r: Rect, radius: f64) -> Shape {
        let s = self.scale;
        Shape { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s, r: radius * s }
    }

    /// Composite `colour` at `alpha * mask` over the canvas, where `clip` (if any) covers.
    fn paint_mask(&mut self, mask: &Mask, colour: [f32; 3], alpha: f32, clip: Option<&Shape>) {
        for j in 0..mask.h {
            for i in 0..mask.w {
                let mut a = mask.a[j * mask.w + i] * alpha;
                if a <= 0.0 {
                    continue;
                }
                let (x, y) = (mask.x0 + i as i64, mask.y0 + j as i64);
                if let Some(shape) = clip {
                    a *= shape.cover(x as f64 + 0.5, y as f64 + 0.5);
                }
                self.blend(x, y, colour, a);
            }
        }
    }

    /// A filled rounded rect (solid colour).
    fn fill(&mut self, r: Rect, radius: f64, colour: [f32; 3], alpha: f32) {
        let shape = self.shape(r, radius);
        let mut mask = Mask::new(shape.bounds(1.0));
        mask.fill_with(|x, y| shape.cover(x, y));
        self.paint_mask(&mask, colour, alpha, None);
    }

    /// The CSS outer shadow `dx dy blur spread colour`, drawn under the box.
    #[allow(clippy::too_many_arguments, reason = "mirrors the CSS box-shadow tuple")]
    fn outer_shadow(&mut self, r: Rect, radius: f64, dx: f64, dy: f64, blur: f64, spread: f64, colour: [f32; 3], alpha: f32) {
        let s = self.scale;
        let shape = self.shape(r, radius).offset(dx * s, dy * s).grow(spread * s);
        let sigma = blur * s / 2.0;
        let mut mask = Mask::new(shape.bounds(3.0 * sigma + 2.0));
        mask.fill_with(|x, y| shape.cover(x, y));
        mask.blur(sigma);
        self.paint_mask(&mask, colour, alpha, None);
    }

    /// The CSS inset shadow: the box's complement, offset and blurred, clipped to the box.
    #[allow(clippy::too_many_arguments, reason = "mirrors the CSS box-shadow tuple")]
    fn inset_shadow(&mut self, r: Rect, radius: f64, dx: f64, dy: f64, blur: f64, spread: f64, colour: [f32; 3], alpha: f32) {
        let s = self.scale;
        let shape = self.shape(r, radius);
        let hole = shape.offset(dx * s, dy * s).grow(-spread * s);
        let sigma = blur * s / 2.0;
        let pad = 3.0 * sigma + dx.abs() * s + dy.abs() * s + spread * s + 2.0;
        let mut mask = Mask::new(shape.bounds(pad));
        mask.fill_with(|x, y| 1.0 - hole.cover(x, y));
        mask.blur(sigma);
        self.paint_mask(&mask, colour, alpha, Some(&shape));
    }

    /// The area between an outer and an inner rounded rect (logical), antialiased on both edges.
    fn ring(&mut self, outer: (Rect, f64), inner: (Rect, f64), colour: [f32; 3], alpha: f32) {
        let outer = self.shape(outer.0, outer.1);
        let inner = self.shape(inner.0, inner.1);
        let mut mask = Mask::new(outer.bounds(1.0));
        mask.fill_with(|x, y| outer.cover(x, y) * (1.0 - inner.cover(x, y)));
        self.paint_mask(&mask, colour, alpha, None);
    }

    /// A line of text: `size` px Roboto, `spacing` px after each glyph, the baseline at `baseline`
    /// (logical), its left edge at `x` (logical). The baseline snaps to whole device px.
    #[allow(clippy::too_many_arguments, reason = "a text run: font, string, box and colour")]
    fn text(&mut self, font: &FontRef<'_>, size: f32, text: &str, x: f64, baseline: f64, spacing: f32, colour: [f32; 3]) {
        let s = self.scale;
        let scale = px_scale(font, size * s as f32);
        let scaled = font.as_scaled(scale);
        let baseline_px = (baseline * s).round() as f32;
        let mut caret = (x * s) as f32;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            let glyph = id.with_scale_and_position(scale, point(caret, baseline_px));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let b = outlined.px_bounds();
                let (ox, oy) = (b.min.x.floor() as i64, b.min.y.floor() as i64);
                outlined.draw(|gx, gy, cov| {
                    self.blend(ox + i64::from(gx), oy + i64::from(gy), colour, cov.powf(TEXT_GAMMA));
                });
            }
            caret += scaled.h_advance(id) + spacing * s as f32;
        }
    }

    fn into_rgba(self) -> Rgba {
        let mut pixels = Vec::with_capacity(self.width * self.height * 4);
        for p in &self.px {
            for &v in p {
                pixels.push(v.round().clamp(0.0, 255.0) as u8);
            }
            pixels.push(255);
        }
        Rgba { width: self.width, height: self.height, pixels }
    }
}

/// The scale for an em of `em_px` pixels. The `PxScale` of `ab_glyph` is the font's pixel height
/// (ascent minus descent), so an em is scaled by the height over units-per-em, as CSS sizes a font.
fn px_scale(font: &FontRef<'_>, em_px: f32) -> PxScale {
    let units_per_em = font.units_per_em().unwrap_or(1.0);
    PxScale::from(em_px * font.height_unscaled() / units_per_em)
}

/// Width in logical px of `text` at `size`, with `spacing` after every glyph (CSS letter-spacing
/// counts the last glyph too).
fn text_width(font: &FontRef<'_>, size: f32, text: &str, spacing: f32) -> f64 {
    let scaled = font.as_scaled(px_scale(font, size));
    text.chars().map(|ch| f64::from(scaled.h_advance(font.glyph_id(ch)) + spacing)).sum()
}

/// The baseline of a `line`-px line box with its top at `top`, for a font of `size` px: the
/// content area (ascent plus descent) is centred in the line box, as CSS does.
fn baseline(font: &FontRef<'_>, size: f32, line: f32, top: f64) -> f64 {
    let scaled = font.as_scaled(px_scale(font, size));
    let (ascent, descent) = (scaled.ascent(), scaled.descent());
    top + f64::from((line - (ascent - descent)) / 2.0 + ascent)
}

/// The screen well and the status strip: outer lip, fill, inset shadows.
fn draw_wells(c: &mut Canvas) {
    let screen = rect(20.0, 20.0, 680.0, 520.0);
    c.outer_shadow(screen, WELL_RADIUS, 0.0, 1.0, 0.0, 0.0, WHITE, 0.07);
    c.fill(screen, WELL_RADIUS, WELL, 1.0);
    c.inset_shadow(screen, WELL_RADIUS, 0.0, 3.0, 8.0, 0.0, BLACK, 0.95);
    c.inset_shadow(screen, WELL_RADIUS, 0.0, 0.0, 0.0, 1.0, BLACK, 0.90);

    let status = rect(20.0, 550.0, 570.0, 36.0);
    c.outer_shadow(status, STATUS_RADIUS, 0.0, 0.0, 0.0, 1.0, BLACK, 1.0);
    c.outer_shadow(status, STATUS_RADIUS, 0.0, 1.0, 0.0, 0.0, WHITE, 0.06);
    c.fill(status, STATUS_RADIUS, STATUS_FILL, 1.0);
    c.inset_shadow(status, STATUS_RADIUS, 0.0, 2.0, 5.0, 0.0, BLACK, 0.95);
}

/// The key slots: each a recessed 6 px rect, its lip and inset shadow, and the panic outline.
fn draw_slots(c: &mut Canvas) {
    for slot in slot_rects() {
        c.outer_shadow(slot, SLOT_RADIUS, 0.0, 1.0, 0.0, 0.0, WHITE, 0.07);
        c.fill(slot, SLOT_RADIUS, WELL, 1.0);
        c.inset_shadow(slot, SLOT_RADIUS, 0.0, 1.0, 2.0, 0.0, BLACK, 0.95);
    }
    // The panic slot's outline: 1.5 px, 2 px outside the slot.
    let panic = rect(797.0, 341.0, 69.0, 30.0);
    let outer = rect(panic.x - 3.5, panic.y - 3.5, panic.w + 7.0, panic.h + 7.0);
    let inner = rect(panic.x - 2.0, panic.y - 2.0, panic.w + 4.0, panic.h + 4.0);
    c.ring((outer, SLOT_RADIUS + 3.5), (inner, SLOT_RADIUS + 2.0), PANIC_OUTLINE, 1.0);
}

/// Every key slot in logical px: setup, the 4 x 3 grid of keys, DEC and INC.
fn slot_rects() -> Vec<Rect> {
    let mut slots = vec![rect(640.0, 552.0, 60.0, 32.0)];
    for row in [227.0, 284.0, 341.0] {
        for col in [720.0, 797.0, 874.0, 951.0] {
            slots.push(rect(col, row, 69.0, 30.0));
        }
    }
    slots.push(rect(920.0, 448.0, 100.0, 34.0));
    slots.push(rect(920.0, 515.0, 100.0, 34.0));
    slots
}

/// The printed key labels: Roboto Condensed Bold 10 px, uppercase, centred over their slot. The
/// label's line box is 12 px high and 5 px above the slot.
fn draw_labels(c: &mut Canvas, font: &FontRef<'_>) {
    const GRID: [[&str; 4]; 3] = [["MODE", "MENU", "FUNC", "TRANSFORM"], ["EXIT", "ENTER", "UP", "DOWN"], ["LEFT", "PANIC", "RIGHT", "BANK"]];
    const COLUMNS: [f64; 4] = [720.0, 797.0, 874.0, 951.0];
    const ROWS: [f64; 3] = [210.0, 267.0, 324.0];
    for (row, names) in GRID.iter().enumerate() {
        for (col, name) in names.iter().enumerate() {
            let colour = if *name == "PANIC" { PANIC_LABEL } else { PRINT };
            centred_label(c, font, name, COLUMNS[col], ROWS[row], 69.0, colour);
        }
    }
    // The value wheel's label: centred in the column left of the DEC and INC keys.
    centred_label(c, font, "VALUE", 720.0, 401.0, 186.0, PRINT);
    centred_label(c, font, "DEC", 920.0, 431.0, 100.0, PRINT);
    centred_label(c, font, "INC", 920.0, 498.0, 100.0, PRINT);
    centred_label(c, font, "SETUP", 600.0, 562.0, 30.0, PRINT);
    status_labels(c, font);
}

#[allow(clippy::too_many_arguments, reason = "a label's text, box and colour")]
fn centred_label(c: &mut Canvas, font: &FontRef<'_>, text: &str, x: f64, top: f64, width: f64, colour: [f32; 3]) {
    let total = text_width(font, LABEL_SIZE, text, LABEL_SPACING);
    let left = x + (width - total) / 2.0;
    let base = baseline(font, LABEL_SIZE, LABEL_LINE, top);
    c.text(font, LABEL_SIZE, text, left, base, LABEL_SPACING, colour);
}

/// SPEED, DROPOUTS and LATENCY: each ends 8 px before its live value, as the status flex row lays
/// them out.
fn status_labels(c: &mut Canvas, font: &FontRef<'_>) {
    for (text, value_x) in [("SPEED", SPEED_TEXT.0), ("DROPOUTS", DROPOUTS_TEXT.0), ("LATENCY", LATENCY_TEXT.0)] {
        let width = text_width(font, STATUS_SIZE, text, STATUS_SPACING);
        c.text(font, STATUS_SIZE, text, f64::from(value_x) - 8.0 - width, STATUS_BASELINE, STATUS_SPACING, STATUS_LABEL);
    }
}

/// The encoder number badges: 15 px circles with a 1 px ring and the digit, 4 per row. Badge `n`
/// sits over its encoder column (the grid's 77 px pitch) at the top of its row.
fn draw_badges(c: &mut Canvas, font: &FontRef<'_>) {
    for n in 0_u8..8 {
        let (col, row) = (f64::from(n % 4), f64::from(n / 4));
        let left = 709.0 + 77.0 * col;
        let top = 20.0 + 88.0 * row;
        let outer = rect(left, top, 15.0, 15.0);
        let inner = rect(left + 1.0, top + 1.0, 13.0, 13.0);
        c.ring((outer, 7.5), (inner, 6.5), BADGE_RING, 1.0);
        let digit = (n + 1).to_string();
        let width = text_width(font, BADGE_SIZE, &digit, 0.0);
        // A 9 px line box, centred in the 15 px badge.
        let base = baseline(font, BADGE_SIZE, BADGE_SIZE, top + 3.0);
        c.text(font, BADGE_SIZE, &digit, left + (15.0 - width) / 2.0, base, 0.0, PRINT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::assets::decode_png;

    const REFERENCE_1X: &[u8] = include_bytes!("../../tests/fixtures/chassis-reference-1x.png");
    const REFERENCE_2X: &[u8] = include_bytes!("../../tests/fixtures/chassis-reference-2x.png");

    #[test]
    fn grain_tile_starts_with_the_juce_sequence() {
        // The first cells of juce::Random(0x5EED), computed by the recipe in scratchpad/tools.
        let expected = [(0, 2), (255, 7), (0, 7), (255, 7), (0, 8), (0, 9), (255, 0), (0, 0)];
        for (cell, (level, alpha)) in grain_tile().iter().zip(expected) {
            assert_eq!((cell.level, cell.alpha), (level, alpha));
        }
        let row1 = [(0, 6), (0, 8), (0, 0), (255, 7), (255, 9), (0, 7), (0, 2), (255, 8)];
        for (cell, (level, alpha)) in grain_tile()[TILE..].iter().zip(row1) {
            assert_eq!((cell.level, cell.alpha), (level, alpha));
        }
        assert_eq!(grain_tile().last().copied(), Some(Grain { level: 0, alpha: 1 }));
        assert!(grain_tile().iter().all(|g| g.alpha <= 9));
    }

    #[test]
    fn plate_matches_the_reference_at_sample_points() {
        for (bytes, scale) in [(REFERENCE_1X, 1), (REFERENCE_2X, 2)] {
            let reference = decode_png(bytes).expect("reference decodes");
            for (x, y) in [(10, 300), (600, 600), (1032, 300), (5, 5), (1000, 590)] {
                let (x, y) = (x * scale, y * scale);
                let i = (y * reference.width + x) * 4;
                let want = [reference.pixels[i], reference.pixels[i + 1], reference.pixels[i + 2]];
                assert_eq!(plate_pixel(x, y, scale), want, "plate at ({x}, {y}) at {scale}x");
            }
        }
    }

    #[test]
    fn plate_gradient_runs_from_top_to_bottom_colour() {
        // The corner cell is (0, 2): the gradient's top colour, barely dimmed by the speck.
        assert_eq!(plate_pixel(0, 0, 1), [48, 48, 51]);
        let last = plate_pixel(0, HEIGHT - 1, 1);
        assert!((i32::from(last[0]) - 0x29).abs() <= 8, "{last:?}");
    }

    #[test]
    fn chassis_matches_the_reference_at_both_scales() {
        for (bytes, scale) in [(REFERENCE_1X, 1), (REFERENCE_2X, 2)] {
            let reference = decode_png(bytes).expect("reference decodes");
            let started = std::time::Instant::now();
            let ours = render(scale);
            let elapsed = started.elapsed();
            let mut total = 0u64;
            let mut plate_total = 0u64;
            let mut plate_count = 0u64;
            let mut plate_mismatch = 0u64;
            for y in 0..ours.height {
                for x in 0..ours.width {
                    let i = (y * ours.width + x) * 4;
                    let is_plate = plate_pixel(x, y, scale) == [reference.pixels[i], reference.pixels[i + 1], reference.pixels[i + 2]];
                    for c in 0..3 {
                        let d = u64::from(ours.pixels[i + c].abs_diff(reference.pixels[i + c]));
                        total += d;
                        if is_plate {
                            plate_total += d;
                            plate_count += 1;
                        }
                    }
                    if is_plate && (0..3).any(|c| ours.pixels[i + c] != reference.pixels[i + c]) {
                        plate_mismatch += 1;
                    }
                }
            }
            let pixels = (ours.width * ours.height * 3) as f64;
            let mean = total as f64 / pixels;
            println!(
                "chassis {scale}x: mean abs diff {mean:.3}/255 over all pixels; plate pixels {plate_count}, \
                 plate mean {:.4}, plate pixels off by any channel {plate_mismatch}; render {elapsed:?}",
                plate_total as f64 / (plate_count.max(1) * 3) as f64
            );
            assert!(mean < 2.0, "{scale}x mean abs diff {mean}");
            assert!(plate_mismatch * 100 <= plate_count, "{scale}x plate: {plate_mismatch} of {plate_count} pixels differ");
        }
    }

    /// Writes the 1x and 2x renders to `CHASSIS_OUT` (a directory), for a visual check:
    /// `CHASSIS_OUT=<dir> cargo test --lib write_chassis_renders -- --ignored`.
    #[test]
    #[ignore = "writes PNG files for a visual check"]
    fn write_chassis_renders() {
        let Ok(dir) = std::env::var("CHASSIS_OUT") else { return };
        for scale in [1, 2] {
            let image = render(scale);
            let file = std::fs::File::create(format!("{dir}/chassis-{scale}x.png")).expect("create png");
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), image.width as u32, image.height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().expect("header").write_image_data(&image.pixels).expect("data");
        }
    }
}
