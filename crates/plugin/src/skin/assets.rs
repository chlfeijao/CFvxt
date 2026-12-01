//! The skin's embedded files: the sprites (1x and 2x) and the fonts. The chassis (the panel's
//! background) is drawn in code by [`super::chassis`], so it has no file here. The placeholder
//! screen photo is never embedded.

use super::layout::Sprite;

/// Sprite file name, 1x bytes, 2x bytes. Every sprite of [`Sprite::ALL`] except the background
/// (the chassis, see [`super::chassis`]) appears once.
pub const SPRITE_FILES: [(&str, &[u8], &[u8]); 21] = [
    (
        "key-rest.png",
        include_bytes!("../../assets/skin/1x/key-rest.png"),
        include_bytes!("../../assets/skin/2x/key-rest.png"),
    ),
    (
        "key-hover.png",
        include_bytes!("../../assets/skin/1x/key-hover.png"),
        include_bytes!("../../assets/skin/2x/key-hover.png"),
    ),
    (
        "key-pressed.png",
        include_bytes!("../../assets/skin/1x/key-pressed.png"),
        include_bytes!("../../assets/skin/2x/key-pressed.png"),
    ),
    (
        "key-wide-rest.png",
        include_bytes!("../../assets/skin/1x/key-wide-rest.png"),
        include_bytes!("../../assets/skin/2x/key-wide-rest.png"),
    ),
    (
        "key-wide-hover.png",
        include_bytes!("../../assets/skin/1x/key-wide-hover.png"),
        include_bytes!("../../assets/skin/2x/key-wide-hover.png"),
    ),
    (
        "key-wide-pressed.png",
        include_bytes!("../../assets/skin/1x/key-wide-pressed.png"),
        include_bytes!("../../assets/skin/2x/key-wide-pressed.png"),
    ),
    (
        "key-setup-rest.png",
        include_bytes!("../../assets/skin/1x/key-setup-rest.png"),
        include_bytes!("../../assets/skin/2x/key-setup-rest.png"),
    ),
    (
        "key-setup-hover.png",
        include_bytes!("../../assets/skin/1x/key-setup-hover.png"),
        include_bytes!("../../assets/skin/2x/key-setup-hover.png"),
    ),
    (
        "key-setup-pressed.png",
        include_bytes!("../../assets/skin/1x/key-setup-pressed.png"),
        include_bytes!("../../assets/skin/2x/key-setup-pressed.png"),
    ),
    (
        "key-lit-red-off.png",
        include_bytes!("../../assets/skin/1x/key-lit-red-off.png"),
        include_bytes!("../../assets/skin/2x/key-lit-red-off.png"),
    ),
    (
        "key-lit-amber-off.png",
        include_bytes!("../../assets/skin/1x/key-lit-amber-off.png"),
        include_bytes!("../../assets/skin/2x/key-lit-amber-off.png"),
    ),
    (
        "key-lit-green-off.png",
        include_bytes!("../../assets/skin/1x/key-lit-green-off.png"),
        include_bytes!("../../assets/skin/2x/key-lit-green-off.png"),
    ),
    (
        "key-lit-red-on.png",
        include_bytes!("../../assets/skin/1x/key-lit-red-on.png"),
        include_bytes!("../../assets/skin/2x/key-lit-red-on.png"),
    ),
    (
        "key-lit-amber-on.png",
        include_bytes!("../../assets/skin/1x/key-lit-amber-on.png"),
        include_bytes!("../../assets/skin/2x/key-lit-amber-on.png"),
    ),
    (
        "key-lit-green-on.png",
        include_bytes!("../../assets/skin/1x/key-lit-green-on.png"),
        include_bytes!("../../assets/skin/2x/key-lit-green-on.png"),
    ),
    (
        "knob-body.png",
        include_bytes!("../../assets/skin/1x/knob-body.png"),
        include_bytes!("../../assets/skin/2x/knob-body.png"),
    ),
    (
        "knob-cap.png",
        include_bytes!("../../assets/skin/1x/knob-cap.png"),
        include_bytes!("../../assets/skin/2x/knob-cap.png"),
    ),
    (
        "knob-dot.png",
        include_bytes!("../../assets/skin/1x/knob-dot.png"),
        include_bytes!("../../assets/skin/2x/knob-dot.png"),
    ),
    (
        "value-body.png",
        include_bytes!("../../assets/skin/1x/value-body.png"),
        include_bytes!("../../assets/skin/2x/value-body.png"),
    ),
    (
        "value-dimple.png",
        include_bytes!("../../assets/skin/1x/value-dimple.png"),
        include_bytes!("../../assets/skin/2x/value-dimple.png"),
    ),
    (
        "status-led-busy.png",
        include_bytes!("../../assets/skin/1x/status-led-busy.png"),
        include_bytes!("../../assets/skin/2x/status-led-busy.png"),
    ),
];

/// `JetBrains Mono` Medium, for the live readouts. Its licence is in `assets/fonts`.
pub const JETBRAINS_MONO: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf");
/// Roboto Condensed Regular and Bold: the loading screen's text.
pub const ROBOTO_CONDENSED: &[u8] = include_bytes!("../../assets/fonts/RobotoCondensed-Regular.ttf");
pub const ROBOTO_CONDENSED_BOLD: &[u8] = include_bytes!("../../assets/fonts/RobotoCondensed-Bold.ttf");

/// The PNG bytes of `sprite` at 1x (`hi` false) or 2x (`hi` true). Empty for the background, which
/// is not a file.
#[must_use]
pub fn sprite_png(hi: bool, sprite: Sprite) -> &'static [u8] {
    let name = sprite.file_name();
    SPRITE_FILES
        .iter()
        .find(|(file, _, _)| *file == name)
        .map_or(&[][..], |(_, x1, x2)| if hi { x2 } else { x1 })
}

/// A decoded image: 8-bit RGBA, straight alpha.
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Decode an 8-bit RGB or RGBA PNG.
///
/// # Errors
/// Fails on malformed data or on any other colour type or bit depth.
pub fn decode_png(bytes: &[u8]) -> Result<Rgba, String> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let data = &buf[..info.buffer_size()];
    let pixels = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => data.to_vec(),
        (png::ColorType::Rgb, png::BitDepth::Eight) => data
            .chunks_exact(3)
            .flat_map(|px| [px[0], px[1], px[2], 255])
            .collect(),
        (color, depth) => return Err(format!("unsupported PNG {color:?} {depth:?}")),
    };
    Ok(Rgba { width: info.width as usize, height: info.height as usize, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sprite_is_embedded_at_both_scales() {
        for sprite in Sprite::ALL.into_iter().filter(|s| *s != Sprite::Background) {
            let x1 = decode_png(sprite_png(false, sprite)).expect("1x sprite decodes");
            let x2 = decode_png(sprite_png(true, sprite)).expect("2x sprite decodes");
            assert_eq!((x2.width, x2.height), (x1.width * 2, x1.height * 2), "{sprite:?}");
        }
    }

    #[test]
    fn the_background_is_not_a_file() {
        assert!(sprite_png(false, Sprite::Background).is_empty());
        assert!(sprite_png(true, Sprite::Background).is_empty());
    }
}
