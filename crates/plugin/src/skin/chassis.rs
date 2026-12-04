//! Shared rasterizing helpers for the LCD skin's panel: a software canvas of opaque RGB with
//! antialiased rounded rects, box and inset shadows, line segments and text drawn with the font the
//! caller passes (the LCD labels use the embedded Roboto Condensed Bold), plus the grain tile of the
//! essence plate recipe (`juce::Random(0x5EED)`) that [`super::xt_chassis`] paints its faceplate with.
//!
//! Everything is in logical px from the canvas's top-left and is scaled by the render's scale
//! factor, so a 2x image is drawn at 2x and not upscaled. Shapes are antialiased from their signed
//! distance; box shadows are a box-blur approximation of a gaussian of CSS's blur radius
//! (sigma = blur / 2).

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

use super::assets::Rgba;

/// The grain tile's side in logical px.
pub(crate) const TILE: usize = 256;

pub(crate) const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
pub(crate) const BLACK: [f32; 3] = [0.0, 0.0, 0.0];

/// Printed label ink, encoder badge ring and digits, status labels, the panic label and outline.
pub(crate) const PRINT: [f32; 3] = [237.0, 237.0, 232.0];

/// Text coverage is raised to this power: browsers' text is heavier than the plain area coverage.
pub(crate) const TEXT_GAMMA: f32 = 0.55;

/// A deterministic copy of `juce::Random`: a 48-bit linear congruential generator.
pub(crate) struct JuceRandom {
    seed: u64,
}

impl JuceRandom {
    const MASK: u64 = (1 << 48) - 1;

    const fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// `juce::Random::nextInt()`: the next 32 bits as a signed value.
    pub(crate) fn next_int(&mut self) -> i32 {
        self.seed = (self.seed.wrapping_mul(0x5_DEEC_E66D).wrapping_add(11)) & Self::MASK;
        (self.seed >> 16) as u32 as i32
    }

    pub(crate) fn next_bool(&mut self) -> bool {
        self.next_int() & 0x4000_0000 != 0
    }

    /// `juce::Random::nextInt(max)`: a value in `0..max`.
    pub(crate) fn next_int_max(&mut self, max: u32) -> u32 {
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

/// An axis-aligned rounded rect in logical px.
#[derive(Clone, Copy)]
pub(crate) struct Rect {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
}

pub(crate) const fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

/// A rounded rect in device px, for coverage tests.
#[derive(Clone, Copy)]
pub(crate) struct Shape {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) r: f64,
}

impl Shape {
    /// Antialiased coverage of the pixel centred at `(px, py)`, from the signed distance.
    pub(crate) fn cover(&self, px: f64, py: f64) -> f32 {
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

    pub(crate) fn offset(self, dx: f64, dy: f64) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }

    /// Grown by `d` on every side (shrunk for negative `d`); the corner radius follows.
    pub(crate) fn grow(self, d: f64) -> Self {
        Self { x: self.x - d, y: self.y - d, w: self.w + 2.0 * d, h: self.h + 2.0 * d, r: (self.r + d).max(0.0) }
    }

    /// Pixel-index bounds `(x0, y0, x1, y1)`, half open, of the shape grown by `pad`.
    pub(crate) fn bounds(&self, pad: f64) -> (i64, i64, i64, i64) {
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
pub(crate) struct Mask {
    x0: i64,
    y0: i64,
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) a: Vec<f32>,
}

impl Mask {
    pub(crate) fn new(bounds: (i64, i64, i64, i64)) -> Self {
        let (x0, y0, x1, y1) = bounds;
        let (w, h) = ((x1 - x0).max(0) as usize, (y1 - y0).max(0) as usize);
        Self { x0, y0, w, h, a: vec![0.0; w * h] }
    }

    pub(crate) fn fill_with(&mut self, f: impl Fn(f64, f64) -> f32) {
        for j in 0..self.h {
            for i in 0..self.w {
                let px = (self.x0 + i as i64) as f64 + 0.5;
                let py = (self.y0 + j as i64) as f64 + 0.5;
                self.a[j * self.w + i] = f(px, py);
            }
        }
    }

    /// Box blur, three passes: the CSS approximation of a gaussian with this sigma.
    pub(crate) fn blur(&mut self, sigma: f64) {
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
pub(crate) fn box_pass(a: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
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
pub(crate) struct Canvas {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) scale: f64,
    pub(crate) px: Vec<[f32; 3]>,
}

impl Canvas {
    /// A black canvas of `width` x `height` logical px at `scale` device px per logical px.
    pub(crate) fn with_size(width: usize, height: usize, scale: usize) -> Self {
        let (width, height) = (width * scale, height * scale);
        Self { width, height, scale: scale as f64, px: vec![[0.0; 3]; width * height] }
    }

    /// Antialiased line segment in logical px (the dial ticks and the screws' slots).
    pub(crate) fn line_seg(&mut self, a: (f64, f64), b: (f64, f64), thickness: f64, colour: [f32; 3], alpha: f32) {
        let s = self.scale;
        let (ax, ay, bx, by) = (a.0 * s, a.1 * s, b.0 * s, b.1 * s);
        let r = thickness * s * 0.5;
        let pad = r + 1.5;
        let ix0 = (ax.min(bx) - pad).floor().max(0.0) as i64;
        let ix1 = (ax.max(bx) + pad).ceil().min(self.width as f64) as i64;
        let iy0 = (ay.min(by) - pad).floor().max(0.0) as i64;
        let iy1 = (ay.max(by) + pad).ceil().min(self.height as f64) as i64;
        let (vx, vy) = (bx - ax, by - ay);
        let len2 = (vx * vx + vy * vy).max(1e-6);
        for py in iy0..iy1 {
            let dy = py as f64 + 0.5 - ay;
            for px in ix0..ix1 {
                let dx = px as f64 + 0.5 - ax;
                let t = ((dx * vx + dy * vy) / len2).clamp(0.0, 1.0);
                let dist = ((dx - vx * t).powi(2) + (dy - vy * t).powi(2)).sqrt() - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0) as f32;
                if cov > 0.0 {
                    self.blend(px, py, colour, cov * alpha);
                }
            }
        }
    }

    pub(crate) fn blend(&mut self, x: i64, y: i64, rgb: [f32; 3], alpha: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height || alpha <= 0.0 {
            return;
        }
        let p = &mut self.px[y as usize * self.width + x as usize];
        for (dst, src) in p.iter_mut().zip(rgb) {
            *dst += (src - *dst) * alpha;
        }
    }

    /// The rounded rect `r` (logical) in device px.
    pub(crate) fn shape(&self, r: Rect, radius: f64) -> Shape {
        let s = self.scale;
        Shape { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s, r: radius * s }
    }

    /// Composite `colour` at `alpha * mask` over the canvas, where `clip` (if any) covers.
    pub(crate) fn paint_mask(&mut self, mask: &Mask, colour: [f32; 3], alpha: f32, clip: Option<&Shape>) {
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
    pub(crate) fn fill(&mut self, r: Rect, radius: f64, colour: [f32; 3], alpha: f32) {
        let shape = self.shape(r, radius);
        let mut mask = Mask::new(shape.bounds(1.0));
        mask.fill_with(|x, y| shape.cover(x, y));
        self.paint_mask(&mask, colour, alpha, None);
    }

    /// The CSS outer shadow `dx dy blur spread colour`, drawn under the box.
    #[allow(clippy::too_many_arguments, reason = "mirrors the CSS box-shadow tuple")]
    pub(crate) fn outer_shadow(&mut self, r: Rect, radius: f64, dx: f64, dy: f64, blur: f64, spread: f64, colour: [f32; 3], alpha: f32) {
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
    pub(crate) fn inset_shadow(&mut self, r: Rect, radius: f64, dx: f64, dy: f64, blur: f64, spread: f64, colour: [f32; 3], alpha: f32) {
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

    /// A line of text: `size` px Roboto, `spacing` px after each glyph, the baseline at `baseline`
    /// (logical), its left edge at `x` (logical). The baseline snaps to whole device px.
    #[allow(clippy::too_many_arguments, reason = "a text run: font, string, box and colour")]
    pub(crate) fn text(&mut self, font: &FontRef<'_>, size: f32, text: &str, x: f64, baseline: f64, spacing: f32, colour: [f32; 3]) {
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

    pub(crate) fn into_rgba(self) -> Rgba {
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
pub(crate) fn px_scale(font: &FontRef<'_>, em_px: f32) -> PxScale {
    let units_per_em = font.units_per_em().unwrap_or(1.0);
    PxScale::from(em_px * font.height_unscaled() / units_per_em)
}

/// Width in logical px of `text` at `size`, with `spacing` after every glyph (CSS letter-spacing
/// counts the last glyph too).
pub(crate) fn text_width(font: &FontRef<'_>, size: f32, text: &str, spacing: f32) -> f64 {
    let scaled = font.as_scaled(px_scale(font, size));
    text.chars().map(|ch| f64::from(scaled.h_advance(font.glyph_id(ch)) + spacing)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grain_tile_starts_with_the_juce_sequence() {
        // The first cells of juce::Random(0x5EED).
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
}
