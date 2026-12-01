//! The panel skin (route A of the handoff): the pre-rendered sprites, drawn in the order of
//! `layout.json`. The geometry and draw list live in [`layout`]; this module uploads the textures
//! once and paints them with egui, plus the live status readouts.

pub mod assets;
pub mod chassis;
pub mod layout;

use std::sync::Arc;

use nih_plug_egui::egui::{Align2, Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

use crate::hub::Snapshot;
use crate::skin::assets::{decode_png, sprite_png, Rgba, JETBRAINS_MONO, ROBOTO_CONDENSED, ROBOTO_CONDENSED_BOLD};
use crate::skin::layout::{Backlight, Blit, Sprite, DROPOUTS_TEXT, LATENCY_TEXT, SPEED_TEXT, STATE_TEXT, STATUS_LED};
use vxt_engine::Status;

/// Family name of the readout font.
const MONO: &str = "JetBrains Mono";
/// Family names of the Roboto Condensed faces (the loading screen's text).
const ROBOTO: &str = "Roboto Condensed";
const ROBOTO_BOLD: &str = "Roboto Condensed Bold";
/// Full-texture UV rect.
const UV: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));

/// Font definitions with the readout font and the Roboto Condensed faces added. Set once when the
/// editor opens.
#[must_use]
pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(MONO.to_owned(), Arc::new(FontData::from_static(JETBRAINS_MONO)));
    fonts.families.insert(FontFamily::Name(MONO.into()), vec![MONO.to_owned()]);
    fonts.font_data.insert(ROBOTO.to_owned(), Arc::new(FontData::from_static(ROBOTO_CONDENSED)));
    fonts.families.insert(FontFamily::Name(ROBOTO.into()), vec![ROBOTO.to_owned()]);
    fonts.font_data.insert(ROBOTO_BOLD.to_owned(), Arc::new(FontData::from_static(ROBOTO_CONDENSED_BOLD)));
    fonts.families.insert(FontFamily::Name(ROBOTO_BOLD.into()), vec![ROBOTO_BOLD.to_owned()]);
    fonts
}

/// The sprites as textures: each one uploaded at 1x and at 2x, once per editor opening. The chassis
/// (the background) is drawn in code ([`chassis`]); its 2x image is 2080 px wide, past the GPU
/// texture limit some backends report (2048), so it is uploaded as two halves and painted side by
/// side.
pub struct Sheet {
    x1: Vec<TextureHandle>,
    /// The 2x sprites; the background has none (see `background_2x`).
    x2: Vec<Option<TextureHandle>>,
    background_2x: [TextureHandle; 2],
}

/// A decoded image as egui's colour image.
fn color_image(image: &Rgba) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.pixels)
}

impl Sheet {
    /// Decode and upload every sprite, and draw the chassis.
    ///
    /// # Errors
    /// Fails if an embedded sprite does not decode (a build error, the tests catch it).
    pub fn load(ctx: &nih_plug_egui::egui::Context) -> Result<Self, String> {
        let upload = |hi: bool, sprite: Sprite| -> Result<TextureHandle, String> {
            let image = decode_png(sprite_png(hi, sprite))?;
            let color = ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.pixels);
            Ok(ctx.load_texture(sprite.file_name(), color, TextureOptions::LINEAR))
        };
        let mut x1 = Vec::with_capacity(Sprite::ALL.len());
        let mut x2 = Vec::with_capacity(Sprite::ALL.len());
        for sprite in Sprite::ALL {
            if sprite == Sprite::Background {
                x1.push(ctx.load_texture(sprite.file_name(), color_image(chassis::image(1)), TextureOptions::LINEAR));
                x2.push(None);
            } else {
                x1.push(upload(false, sprite)?);
                x2.push(Some(upload(true, sprite)?));
            }
        }
        let background = chassis::image(2);
        let half = background.width / 2;
        let mut halves = Vec::with_capacity(2);
        for column in [0, half] {
            let pixels: Vec<u8> = background
                .pixels
                .chunks_exact(background.width * 4)
                .flat_map(|row| row[column * 4..(column + half) * 4].iter().copied())
                .collect();
            let color = ColorImage::from_rgba_unmultiplied([half, background.height], &pixels);
            halves.push(ctx.load_texture("background-2x-half", color, TextureOptions::LINEAR));
        }
        let [left, right]: [TextureHandle; 2] = halves.try_into().map_err(|_| "two background halves".to_owned())?;
        Ok(Self { x1, x2, background_2x: [left, right] })
    }

    fn texture(&self, hi: bool, sprite: Sprite) -> &TextureHandle {
        let index = Sprite::ALL.iter().position(|s| *s == sprite).unwrap_or(0);
        match (hi, &self.x2[index]) {
            (true, Some(texture)) => texture,
            _ => &self.x1[index],
        }
    }
}

/// Whether the device needs the 2x sprites: a scale factor of 1.5 or more.
#[must_use]
pub fn wants_2x(pixels_per_point: f32) -> bool {
    pixels_per_point >= 1.5
}

/// Paint one sprite with its top-left at `origin + blit`, snapped to device pixels. The sprite is
/// shown at its 1x size, so the 2x texture is drawn at half its pixel size.
#[allow(clippy::cast_precision_loss, reason = "the background has two halves; the index is 0 or 1")]
pub fn paint_blit(painter: &Painter, sheet: &Sheet, pixels_per_point: f32, origin: Pos2, blit: &Blit) {
    let hi = wants_2x(pixels_per_point);
    if hi && blit.sprite == Sprite::Background {
        // Two halves, each half the background's logical width.
        for (i, texture) in sheet.background_2x.iter().enumerate() {
            let half = texture.size_vec2() / 2.0;
            let x = blit.x + half.x * i as f32;
            let pos = snap(origin + Vec2::new(x, blit.y), pixels_per_point);
            painter.image(texture.id(), Rect::from_min_size(pos, half), UV, Color32::WHITE);
        }
        return;
    }
    let texture = sheet.texture(hi, blit.sprite);
    let scale = if hi { 2.0 } else { 1.0 };
    let size: Vec2 = texture.size_vec2() / scale;
    let pos = snap(origin + Vec2::new(blit.x, blit.y), pixels_per_point);
    painter.image(texture.id(), Rect::from_min_size(pos, size), UV, Color32::WHITE);
}

/// Round a point to the device pixel grid.
fn snap(p: Pos2, pixels_per_point: f32) -> Pos2 {
    Pos2::new((p.x * pixels_per_point).round() / pixels_per_point, (p.y * pixels_per_point).round() / pixels_per_point)
}

/// The status LED's state, with its colour (the busy LED is the amber sprite).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Led {
    /// Booting or loading: amber, drawn as the sprite.
    Busy,
    /// Ready with no dropouts: green.
    Ready,
    /// Ready with dropouts, or an error: red.
    Warn,
    /// No package: dim grey.
    Idle,
}

/// The LED and the state word the status strip shows for a snapshot.
#[must_use]
pub fn state_of(snap: &Snapshot) -> (Led, &'static str) {
    if snap.error.is_some() {
        return (Led::Warn, "ERROR");
    }
    match &snap.status {
        None if snap.package.is_none() => (Led::Idle, "NO PACKAGE"),
        None | Some(Status::Starting | Status::Booting { .. }) => (Led::Busy, "BOOTING\u{2026}"),
        Some(Status::LoadingSnapshot) => (Led::Busy, "LOADING\u{2026}"),
        Some(Status::Ready { .. }) => {
            let dropouts = snap.stats.map_or(0, |s| s.underrun_calls);
            (if dropouts > 0 { Led::Warn } else { Led::Ready }, "READY")
        }
        Some(Status::Failed(_)) => (Led::Warn, "ERROR"),
    }
}

/// The live readouts of the status strip.
pub struct Readouts {
    pub state: &'static str,
    pub speed: String,
    pub dropouts: String,
    pub latency: String,
}

/// The readout colour of a backlight.
#[must_use]
pub fn readout(backlight: Backlight) -> Color32 {
    match backlight {
        Backlight::Red => Color32::from_rgb(0xFF, 0x5A, 0x3E),
        Backlight::Amber => Color32::from_rgb(0xFF, 0xB4, 0x3A),
        Backlight::Green => Color32::from_rgb(0x7C, 0xE8, 0x5A),
    }
}

/// The font family `name` at `size`, or `fallback` while egui has not bound the family yet. egui
/// applies fonts set in one pass from the next pass on, so the first frame after the editor opens
/// falls back.
#[must_use]
fn named(painter: &Painter, name: &str, size: f32, fallback: FontFamily) -> FontId {
    let family = FontFamily::Name(name.into());
    let bound = painter.ctx().fonts(|fonts| fonts.families().contains(&family));
    FontId::new(size, if bound { family } else { fallback })
}

/// The readout font at `size`.
#[must_use]
pub fn mono(painter: &Painter, size: f32) -> FontId {
    named(painter, MONO, size, FontFamily::Monospace)
}

/// Draw the status strip's live parts on top of the background: the LED (a circle unless busy),
/// the state word with letter spacing, and the three values. `origin` is the window's top-left.
pub fn draw_status(painter: &Painter, origin: Pos2, led: Led, readouts: &Readouts, backlight: Backlight) {
    let colour = readout(backlight);
    let led_colour = match led {
        Led::Ready => Some(Color32::from_rgb(0x5A, 0xA4, 0x2F)),
        Led::Warn => Some(Color32::from_rgb(0xE0, 0x36, 0x2A)),
        Led::Idle => Some(Color32::from_rgb(0x3A, 0x3F, 0x47)),
        Led::Busy => None,
    };
    if let Some(c) = led_colour {
        let centre = origin + Vec2::new(STATUS_LED.x + STATUS_LED.w / 2.0, STATUS_LED.y + STATUS_LED.h / 2.0);
        painter.circle_filled(centre, STATUS_LED.w / 2.0, c);
    }
    spaced(painter, origin + point(STATE_TEXT), readouts.state, 10.5, 0.42, colour);
    painter.text(origin + point(SPEED_TEXT), Align2::LEFT_TOP, &readouts.speed, mono(painter, 12.0), colour);
    painter.text(origin + point(DROPOUTS_TEXT), Align2::LEFT_TOP, &readouts.dropouts, mono(painter, 12.0), colour);
    painter.text(origin + point(LATENCY_TEXT), Align2::LEFT_TOP, &readouts.latency, mono(painter, 12.0), colour);
}

/// What the LCD shows instead of the engine's picture: the engine's state in words, with a bar.
#[derive(Clone, Debug, PartialEq)]
pub enum Loading {
    /// Starting, or ready but without a first picture yet.
    Starting,
    /// Booting from the package: the percentage of the boot cycles, 0 to 100.
    Booting(f32),
    /// Reading the cached boot snapshot. No percentage is known.
    ReadingSnapshot,
    /// The engine could not start or stopped, with its message.
    Error(String),
    /// No package has been chosen.
    NoPackage,
}

/// The loading view for a snapshot, or `None` when the live LCD should show: the engine is ready and
/// its first framebuffer has arrived (`first_frame`).
#[must_use]
pub fn loading_of(snap: &Snapshot, first_frame: bool) -> Option<Loading> {
    if let Some(error) = &snap.error {
        return Some(Loading::Error(error.clone()));
    }
    match &snap.status {
        None if snap.package.is_none() => Some(Loading::NoPackage),
        Some(Status::LoadingSnapshot) => Some(Loading::ReadingSnapshot),
        Some(Status::Booting { percent }) => Some(Loading::Booting(percent.clamp(0.0, 100.0))),
        Some(Status::Failed(message)) => Some(Loading::Error(message.clone())),
        Some(Status::Ready { .. }) if first_frame => None,
        None | Some(Status::Starting | Status::Ready { .. }) => Some(Loading::Starting),
    }
}

/// The progress bar under a loading line.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bar {
    /// No bar.
    Hidden,
    /// A known fraction, 0 to 1.
    Fraction(f32),
    /// Nothing known about the progress: a short segment sweeps along the track.
    Moving,
}

impl Loading {
    fn bar(&self) -> Bar {
        match self {
            Loading::Booting(percent) => Bar::Fraction(percent / 100.0),
            Loading::Starting | Loading::ReadingSnapshot => Bar::Moving,
            Loading::Error(_) | Loading::NoPackage => Bar::Hidden,
        }
    }

    /// The state in words.
    fn line(&self) -> String {
        match self {
            Loading::Starting => "Starting\u{2026}".into(),
            Loading::Booting(percent) => format!("Booting the V-Synth XT OS\u{2026} {percent:.0}%"),
            Loading::ReadingSnapshot => "Loading saved state\u{2026}".into(),
            Loading::Error(_) => "The engine did not start".into(),
            Loading::NoPackage => "No package chosen".into(),
        }
    }
}

/// The LCD's loading screen: the dark of the faceplate, the plugin's name, the state in words, a bar
/// and, for errors and no package, what to do. Fills `screen` (the LCD rect, 640 x 480).
/// Asks for a repaint about 30 times a second, for the moving bar and the boot percentage.
#[allow(clippy::cast_possible_truncation, reason = "the sweep phase is a fraction in 0..1, which f32 holds")]
pub fn draw_loading(painter: &Painter, screen: Rect, view: &Loading, backlight: Backlight) {
    painter.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    painter.rect_filled(screen, 0.0, LOADING_BG);
    let centre = screen.center();
    let accent = readout(backlight);
    painter.text(
        Pos2::new(centre.x, centre.y - 96.0),
        Align2::CENTER_TOP,
        "VXT EMULATOR",
        named(painter, ROBOTO_BOLD, 30.0, FontFamily::Proportional),
        accent,
    );
    painter.text(
        Pos2::new(centre.x, centre.y - 24.0),
        Align2::CENTER_TOP,
        view.line(),
        mono(painter, 16.0),
        LOADING_TEXT,
    );
    let track = Rect::from_min_size(Pos2::new(centre.x - LOADING_BAR / 2.0, centre.y + 12.0), Vec2::new(LOADING_BAR, 4.0));
    match view.bar() {
        Bar::Hidden => {}
        Bar::Fraction(fraction) => {
            painter.rect_filled(track, 0.0, LOADING_TRACK);
            let fill = Rect::from_min_size(track.min, Vec2::new(track.width() * fraction.clamp(0.0, 1.0), track.height()));
            painter.rect_filled(fill, 0.0, accent);
        }
        Bar::Moving => {
            painter.rect_filled(track, 0.0, LOADING_TRACK);
            let time = painter.ctx().input(|i| i.time);
            let phase = (time * 0.6).fract() as f32;
            let left = track.min.x + phase * (LOADING_BAR + LOADING_SWEEP) - LOADING_SWEEP;
            let segment = Rect::from_min_max(Pos2::new(left, track.min.y), Pos2::new(left + LOADING_SWEEP, track.max.y));
            painter.with_clip_rect(track).rect_filled(segment, 0.0, accent);
        }
    }
    let mut y = centre.y + 40.0;
    if let Loading::Error(message) = view {
        let shown: String = message.chars().take(90).collect();
        painter.text(Pos2::new(centre.x, y), Align2::CENTER_TOP, shown, named(painter, ROBOTO, 15.0, FontFamily::Proportional), LOADING_MUTED);
        y += 26.0;
    }
    if matches!(view, Loading::Error(_) | Loading::NoPackage) {
        painter.text(
            Pos2::new(centre.x, y),
            Align2::CENTER_TOP,
            "Choose the V-Synth XT OS package ZIP in SETUP",
            named(painter, ROBOTO, 16.0, FontFamily::Proportional),
            LOADING_MUTED,
        );
    }
}

/// Loading screen colours and bar sizes.
const LOADING_BG: Color32 = Color32::from_rgb(0x0B, 0x0C, 0x0E);
const LOADING_TEXT: Color32 = Color32::from_rgb(0xE6, 0xE4, 0xDE);
const LOADING_MUTED: Color32 = Color32::from_rgb(0x9A, 0x9C, 0xA2);
const LOADING_TRACK: Color32 = Color32::from_rgb(0x2A, 0x2C, 0x31);
/// Width of the progress bar, and of the moving segment on an unknown one.
const LOADING_BAR: f32 = 360.0;
const LOADING_SWEEP: f32 = 96.0;

fn point(p: (f32, f32)) -> Vec2 {
    Vec2::new(p.0, p.1)
}

/// Draw `text` one glyph at a time with `spacing` extra px between glyphs (egui has no letter
/// spacing).
fn spaced(painter: &Painter, pos: Pos2, text: &str, size: f32, spacing: f32, colour: Color32) {
    let mut x = pos.x;
    for ch in text.chars() {
        let rect = painter.text(Pos2::new(x, pos.y), Align2::LEFT_TOP, ch, mono(painter, size), colour);
        x += rect.width() + spacing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::layout::{Key, Scene, ENCODERS, SCREEN, STATUS_WELL, VALUE_BODY};

    const REFERENCE_1X: &[u8] = include_bytes!("../../tests/fixtures/skin-reference-1x.png");
    const REFERENCE_2X: &[u8] = include_bytes!("../../tests/fixtures/skin-reference-2x.png");

    /// The reference's state: the FUNC page key lit, encoders at their spec angles, no hover.
    fn reference_scene() -> Scene {
        let mut scene = Scene { encoder_degrees: [-40.0, 20.0, -105.0, 135.0, -135.0, 0.0, -75.0, 45.0], ..Scene::default() };
        scene.keys[layout::Key::Func as usize].lit = true;
        scene
    }

    /// Software compositing of the draw list at `scale`: source-over in sRGB, as the browser and
    /// egui do. Sprites land on whole device pixels, as `paint_blit` snaps them.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_precision_loss, clippy::cast_sign_loss, clippy::many_single_char_names, reason = "test helper on small coordinates")]
    fn composite(scale: usize, scene: &Scene) -> Rgba {
        let (w, h) = (1040 * scale, 606 * scale);
        let mut canvas = vec![0u8; w * h * 4];
        let mut blits = Vec::new();
        scene.blits(&mut blits);
        let decoded = |sprite: Sprite| decode_png(sprite_png(scale == 2, sprite)).expect("sprite decodes");
        for blit in blits {
            let owned;
            let img: &Rgba = if blit.sprite == Sprite::Background {
                chassis::image(scale)
            } else {
                owned = decoded(blit.sprite);
                &owned
            };
            let dx = (blit.x * scale as f32).round() as i64;
            let dy = (blit.y * scale as f32).round() as i64;
            for j in 0..img.height {
                for i in 0..img.width {
                    let (x, y) = (dx + i as i64, dy + j as i64);
                    if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                        continue;
                    }
                    let s = (j * img.width + i) * 4;
                    let d = (y as usize * w + x as usize) * 4;
                    let a = u32::from(img.pixels[s + 3]);
                    for c in 0..3 {
                        let src = u32::from(img.pixels[s + c]);
                        let dst = u32::from(canvas[d + c]);
                        canvas[d + c] = ((src * a + dst * (255 - a) + 127) / 255) as u8;
                    }
                    canvas[d + 3] = 255;
                }
            }
        }
        Rgba { width: w, height: h, pixels: canvas }
    }

    /// Whether the logical point `(x, y)` is in the layout that the sprites and the chassis draw:
    /// a key's slot and its printed label, an encoder's body and badge, the value wheel and its
    /// label, or the screen well's frame. The reference's plate is the handoff's brushed one and
    /// the reference draws grey knob caps that the skin leaves out (see `layout`), so the plate
    /// corners and the caps are not compared.
    fn in_layout(x: f32, y: f32) -> bool {
        let within = |x0: f32, y0: f32, w: f32, h: f32| x >= x0 && x < x0 + w && y >= y0 && y < y0 + h;
        let disc = |cx: f32, cy: f32, r: f32| (x - cx).powi(2) + (y - cy).powi(2) < r * r;
        let keys = Key::ALL.iter().any(|k| {
            let a = k.area();
            within(a.x - 4.0, a.y - 20.0, a.w + 8.0, a.h + 26.0)
        });
        let encoders = ENCODERS.iter().any(|&(x0, y0)| {
            let (cx, cy) = (x0 + 32.0, y0 + 30.5);
            (disc(cx, cy, 38.0) && !disc(cx, cy, 19.0)) || within(x0 - 14.0, y0 - 9.0, 15.0, 15.0)
        });
        let wheel = disc(VALUE_BODY.x + 75.0, VALUE_BODY.y + 75.0, 90.0) || within(720.0, 395.0, 186.0, 30.0);
        keys || encoders || wheel || within(20.0, 20.0, 680.0, 520.0)
    }

    /// The reference's plate at each device row: the median of its left margin, which no element
    /// reaches (the wells start at 20 px).
    fn plate_by_row(reference: &Rgba, scale: usize) -> Vec<[u8; 3]> {
        let margin = 16 * scale;
        (0..reference.height)
            .map(|y| {
                let mut channel = |c: usize| {
                    let mut v: Vec<u8> = (0..margin).map(|x| reference.pixels[(y * reference.width + x) * 4 + c]).collect();
                    v.sort_unstable();
                    v[v.len() / 2]
                };
                [channel(0), channel(1), channel(2)]
            })
            .collect()
    }

    /// Levels within which a reference pixel is panel tone: the reference's brushed plate varies by
    /// several levels, and the sprites' shadows fade into the plate.
    const PANEL_TONE: u8 = 10;

    /// Mean absolute RGB difference over the layout (see [`in_layout`]), outside the LCD and the
    /// status strip, which the reference shows with placeholder and live text. Pixels within
    /// [`PANEL_TONE`] levels of the reference's plate at their row are panel tone and are not
    /// compared.
    #[allow(clippy::cast_precision_loss, reason = "test helper: pixel counts stay far below 2^52")]
    fn masked_mean_diff(ours: &Rgba, reference: &Rgba, scale: usize) -> f64 {
        let inside = |r: layout::Area, x: usize, y: usize| {
            let s = scale as f32;
            let (px, py) = (x as f32, y as f32);
            px >= r.x * s && px < (r.x + r.w) * s && py >= r.y * s && py < (r.y + r.h) * s
        };
        let plate = plate_by_row(reference, scale);
        let mut total = 0u64;
        let mut count = 0u64;
        for y in 0..ours.height {
            for x in 0..ours.width {
                if inside(SCREEN, x, y) || inside(STATUS_WELL, x, y) {
                    continue;
                }
                let s = scale as f32;
                if !in_layout((x as f32 + 0.5) / s, (y as f32 + 0.5) / s) {
                    continue;
                }
                let i = (y * ours.width + x) * 4;
                let is_plate = (0..3).all(|c| reference.pixels[i + c].abs_diff(plate[y][c]) <= PANEL_TONE);
                if is_plate {
                    continue;
                }
                for c in 0..3 {
                    total += u64::from(ours.pixels[i + c].abs_diff(reference.pixels[i + c]));
                    count += 1;
                }
            }
        }
        total as f64 / count as f64
    }

    #[test]
    fn static_layers_match_the_reference_render_at_1x() {
        let reference = decode_png(REFERENCE_1X).expect("reference decodes");
        let diff = masked_mean_diff(&composite(1, &reference_scene()), &reference, 1);
        println!("skin 1x mean abs diff: {diff:.3} / 255");
        assert!(diff < 2.0, "1x mean abs diff {diff}");
    }

    #[test]
    fn static_layers_match_the_reference_render_at_2x() {
        let reference = decode_png(REFERENCE_2X).expect("reference decodes");
        let diff = masked_mean_diff(&composite(2, &reference_scene()), &reference, 2);
        println!("skin 2x mean abs diff: {diff:.3} / 255");
        assert!(diff < 2.0, "2x mean abs diff {diff}");
    }

    #[test]
    fn readout_colours_follow_the_backlight() {
        assert_eq!(readout(Backlight::Red), Color32::from_rgb(0xFF, 0x5A, 0x3E));
        assert_ne!(readout(Backlight::Amber), readout(Backlight::Green));
    }

    #[test]
    fn loading_screen_shows_until_the_first_picture_of_a_ready_engine() {
        let snap = |status: Option<Status>, package: Option<&str>, error: Option<&str>| Snapshot {
            package: package.map(Into::into),
            status,
            error: error.map(Into::into),
            stats: None,
        };
        let ready = || Status::Ready { from_cache: true, elapsed: std::time::Duration::ZERO };
        assert_eq!(loading_of(&snap(None, None, None), false), Some(Loading::NoPackage));
        assert_eq!(loading_of(&snap(None, Some("a.zip"), None), false), Some(Loading::Starting));
        assert_eq!(loading_of(&snap(Some(Status::Starting), Some("a.zip"), None), false), Some(Loading::Starting));
        assert_eq!(
            loading_of(&snap(Some(Status::LoadingSnapshot), Some("a.zip"), None), false),
            Some(Loading::ReadingSnapshot)
        );
        assert_eq!(
            loading_of(&snap(Some(Status::Booting { percent: 42.4 }), Some("a.zip"), None), false),
            Some(Loading::Booting(42.4))
        );
        assert_eq!(
            loading_of(&snap(Some(Status::Failed("bad zip".into())), Some("a.zip"), None), true),
            Some(Loading::Error("bad zip".into()))
        );
        assert_eq!(loading_of(&snap(None, None, Some("no OS")), false), Some(Loading::Error("no OS".into())));
        assert_eq!(loading_of(&snap(Some(ready()), Some("a.zip"), None), false), Some(Loading::Starting));
        assert_eq!(loading_of(&snap(Some(ready()), Some("a.zip"), None), true), None);
    }

    #[test]
    fn boot_line_and_bar_follow_the_percentage() {
        assert_eq!(Loading::Booting(42.4).line(), "Booting the V-Synth XT OS\u{2026} 42%");
        assert!(matches!(Loading::Booting(42.4).bar(), Bar::Fraction(f) if (f - 0.424).abs() < 1e-6));
        assert_eq!(Loading::ReadingSnapshot.bar(), Bar::Moving);
        assert_eq!(Loading::NoPackage.bar(), Bar::Hidden);
    }

    #[test]
    fn two_x_is_chosen_from_the_scale_factor() {
        assert!(!wants_2x(1.0));
        assert!(wants_2x(2.0));
    }
}
