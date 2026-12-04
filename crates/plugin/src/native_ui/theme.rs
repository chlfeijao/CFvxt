//! Monochrome studio palette for the native HD synth screen.
//!
//! Near-black ground, white line ink, grey hairlines and a single orange highlight that marks the
//! one active thing on screen (selected tab, edited value, active zone, power-on LED, drag).

use nih_plug_egui::egui::{Color32, FontId, Painter};

use crate::skin;

/// Screen ground (`#0A0A0A`).
pub const VOID: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);
/// Top and bottom bars share the ground; they are separated by hairlines only.
pub const TOP_BAR: Color32 = VOID;
/// Recessed graph wells (envelopes, waveform, pitch readouts).
pub const TELEMETRY: Color32 = Color32::from_rgb(0x07, 0x07, 0x07);
/// Module card body: barely lifted from the ground, cards are mostly hairline outlines.
pub const CARD: Color32 = Color32::from_rgb(0x0C, 0x0C, 0x0C);
/// Module card header strip (no separate fill, the divider is a hairline).
pub const CARD_HEADER: Color32 = CARD;
/// Raised control surface (steppers, pressed states).
pub const ELEVATED: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
/// Hover surface.
pub const HOVER: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);
/// Idle groove or track colour (unlit LED bars, inactive graph ticks).
pub const TRACK: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
/// Dot colour of the dotted graph grids.
pub const GRID: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x2C);
/// 1 px structural hairline.
pub const HAIRLINE: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
/// Stronger hairline for outlines of controls and hovered elements.
pub const HAIRLINE_HI: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3A);

/// The one accent: orange `#FF5A1F`. Selection, active tab, value being edited, active zone.
pub const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x1F);

/// Primary ink (`#EDEDED`): values, names, line graphics.
pub const INK: Color32 = Color32::from_rgb(0xED, 0xED, 0xED);
/// Secondary ink (`#8A8A8A`): tiny uppercase labels.
pub const INK_SEC: Color32 = Color32::from_rgb(0x8A, 0x8A, 0x8A);
/// Muted ink (`#4E4E4E`): disabled and inactive text.
pub const INK_MUTED: Color32 = Color32::from_rgb(0x4E, 0x4E, 0x4E);

/// Return `color` with a custom alpha channel (0..=255).
#[must_use]
pub fn with_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

#[must_use]
pub fn font_mono(painter: &Painter, size: f32) -> FontId {
    skin::geist_mono(painter, size)
}

#[must_use]
pub fn font_ui(painter: &Painter, size: f32) -> FontId {
    skin::geist(painter, size)
}

#[must_use]
pub fn font_ui_bold(painter: &Painter, size: f32) -> FontId {
    // Geist has one weight drawn here (400); bold is not faked by stroking.
    skin::geist(painter, size)
}
