//! Panel geometry and settings shared by the skins.
//!
//! All numbers are logical px from the window's top-left. Nothing here depends on egui. The HD
//! panel (`panels::hd`) and the hardware-copy panel (`panels::xt`) keep their own layouts; this
//! module holds the pieces they share: the rectangle type, the encoder travel and the skin and
//! backlight settings.

/// An axis-aligned rectangle in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

/// Encoder pointer travel: from -135 degrees (value 0) to +135 degrees (value 127).
pub const ENCODER_MIN_DEG: f32 = -135.0;
pub const ENCODER_MAX_DEG: f32 = 135.0;
/// Rotation of the value wheel per detent.
pub const DEGREES_PER_STEP: f32 = 12.0;

/// Visual skin mode:
/// - `Hd`: Obsidian studio chassis + live 4× HD (`1280×960`) vector LCD renderer from SH-4 OS calls.
/// - `Lcd`: hardware-copy front panel around the original `320×240` LCD.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkinMode {
    #[default]
    Hd,
    Lcd,
}

impl SkinMode {
    /// All supported skins, in UI order.
    pub const ALL: [SkinMode; 2] = [SkinMode::Hd, SkinMode::Lcd];

    /// The stable string persisted in plugin state (`VxtParams::skin`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            SkinMode::Hd => "hd",
            SkinMode::Lcd => "lcd",
        }
    }

    /// Human-readable label shown in the SETUP popover.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            SkinMode::Hd => "HD editor",
            SkinMode::Lcd => "Original panel (LCD)",
        }
    }

    /// Parse a persisted skin name (case-insensitive).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "hd" | "hd-vsynth" => Some(SkinMode::Hd),
            "lcd" | "original-xt" | "original" => Some(SkinMode::Lcd),
            _ => None,
        }
    }
}

/// Backlight colour: the page keys' lit colour and the status readout colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backlight {
    #[default]
    Red,
    Amber,
    Green,
}

impl Backlight {
    /// The name the setting is stored under.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Backlight::Red => "red",
            Backlight::Amber => "amber",
            Backlight::Green => "green",
        }
    }

    /// The backlight named `name` (case-insensitive), if any.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "red" => Some(Backlight::Red),
            "amber" => Some(Backlight::Amber),
            "green" => Some(Backlight::Green),
            _ => None,
        }
    }
}

/// The encoder value (0..=127) as a pointer angle in degrees.
#[must_use]
pub fn encoder_degrees(value: u8) -> f32 {
    ENCODER_MIN_DEG + (ENCODER_MAX_DEG - ENCODER_MIN_DEG) * f32::from(value) / 127.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_degrees_span_the_travel() {
        assert!((encoder_degrees(0) + 135.0).abs() < 1e-4);
        assert!((encoder_degrees(127) - 135.0).abs() < 1e-4);
        assert!(encoder_degrees(64).abs() < 2.2);
    }

    #[test]
    fn backlight_names_round_trip() {
        for b in [Backlight::Red, Backlight::Amber, Backlight::Green] {
            assert_eq!(Backlight::from_name(b.name()), Some(b));
        }
        assert_eq!(Backlight::from_name("blue"), None);
    }
}
