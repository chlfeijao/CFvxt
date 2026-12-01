//! Panel geometry and draw order, from the handoff's `spec/layout.json`.
//!
//! All numbers are logical px from the window's top-left. Nothing here depends on egui:
//! [`Scene::blits`] returns the sprites to paint, in draw order, and the egui painter and the
//! pixel test both consume that list.

/// Sprite margin for shadows and glows: every sprite is drawn at its element's rect minus this.
pub const MARGIN: f32 = 64.0;
/// Offset of a lit key while it is pressed, in px.
pub const PRESS_OFFSET: f32 = 1.0;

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

/// The LCD: 640 x 480 at (40, 40), a 320 x 240 LCD at 2x.
pub const SCREEN: Area = Area::new(40.0, 40.0, 640.0, 480.0);
/// The status strip's recessed well. The LCD and the status text are masked when comparing renders.
#[cfg(test)]
pub const STATUS_WELL: Area = Area::new(20.0, 550.0, 570.0, 36.0);
/// The status LED (drawn as the amber sprite while busy, as a circle otherwise).
pub const STATUS_LED: Area = Area::new(34.0, 565.0, 6.0, 6.0);
/// Top-left of the live readouts. Their boxes are 14 px (state) and 16 px (values) high.
pub const STATE_TEXT: (f32, f32) = (47.0, 561.0);
pub const SPEED_TEXT: (f32, f32) = (160.06, 560.0);
pub const DROPOUTS_TEXT: (f32, f32) = (268.38, 560.0);
pub const LATENCY_TEXT: (f32, f32) = (347.2, 560.0);

/// Kind of key cap, which picks its sprites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Backlit page key: lit while held (the firmware's LED packets are not decoded yet).
    Page,
    /// Rubber key with rest, hover and pressed sprites.
    Normal,
    /// The wide DEC and INC keys.
    Wide,
    /// The small SETUP key.
    Small,
}

/// The keys of the panel. The discriminant indexes [`Scene::keys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Key {
    Mode,
    Menu,
    Func,
    Transform,
    Exit,
    Enter,
    Up,
    Down,
    Left,
    Panic,
    Right,
    Bank,
    Dec,
    Inc,
    Setup,
}

/// Number of keys on the panel.
pub const KEY_COUNT: usize = 15;

impl Key {
    /// Every key, in discriminant order.
    pub const ALL: [Key; KEY_COUNT] = [
        Key::Mode,
        Key::Menu,
        Key::Func,
        Key::Transform,
        Key::Exit,
        Key::Enter,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Panic,
        Key::Right,
        Key::Bank,
        Key::Dec,
        Key::Inc,
        Key::Setup,
    ];

    /// The key cap's rect.
    #[must_use]
    pub const fn area(self) -> Area {
        match self {
            Key::Mode => Area::new(723.0, 230.0, 63.0, 24.0),
            Key::Menu => Area::new(800.0, 230.0, 63.0, 24.0),
            Key::Func => Area::new(877.0, 230.0, 63.0, 24.0),
            Key::Transform => Area::new(954.0, 230.0, 63.0, 24.0),
            Key::Exit => Area::new(723.0, 287.0, 63.0, 24.0),
            Key::Enter => Area::new(800.0, 287.0, 63.0, 24.0),
            Key::Up => Area::new(877.0, 287.0, 63.0, 24.0),
            Key::Down => Area::new(954.0, 287.0, 63.0, 24.0),
            Key::Left => Area::new(723.0, 344.0, 63.0, 24.0),
            Key::Panic => Area::new(800.0, 344.0, 63.0, 24.0),
            Key::Right => Area::new(877.0, 344.0, 63.0, 24.0),
            Key::Bank => Area::new(954.0, 344.0, 63.0, 24.0),
            Key::Dec => Area::new(923.0, 451.0, 94.0, 28.0),
            Key::Inc => Area::new(923.0, 518.0, 94.0, 28.0),
            Key::Setup => Area::new(643.0, 555.0, 54.0, 26.0),
        }
    }

    /// The key's cap kind.
    #[must_use]
    pub const fn kind(self) -> Kind {
        match self {
            Key::Mode | Key::Menu | Key::Func | Key::Transform => Kind::Page,
            Key::Dec | Key::Inc => Kind::Wide,
            Key::Setup => Kind::Small,
            _ => Kind::Normal,
        }
    }
}

/// Number of encoders on the panel: edit knobs 1 to 8, in a 4 x 2 grid.
pub const ENCODER_COUNT: usize = 8;
/// Encoder body rects (64 x 64), in panel order: row by row, left to right. The bodies start at the
/// key columns' left edges (723, 800, 877, 954), so each body centre sits 0.5 px right of its key's.
pub const ENCODERS: [(f32, f32); ENCODER_COUNT] = [
    (723.0, 29.0),
    (800.0, 29.0),
    (877.0, 29.0),
    (954.0, 29.0),
    (723.0, 117.0),
    (800.0, 117.0),
    (877.0, 117.0),
    (954.0, 117.0),
];
/// Body size of an encoder.
pub const ENCODER_SIZE: f32 = 64.0;
/// Rotor centre, relative to the body's top-left.
pub const ENCODER_CENTRE: (f32, f32) = (32.0, 30.5);
/// Radius of the position dot's orbit.
pub const DOT_RADIUS: f32 = 22.5;
/// Encoder pointer travel: from -135 degrees (value 0) to +135 degrees (value 127).
pub const ENCODER_MIN_DEG: f32 = -135.0;
pub const ENCODER_MAX_DEG: f32 = 135.0;
/// The value wheel's body (150 x 150).
pub const VALUE_BODY: Area = Area::new(738.0, 424.0, 150.0, 150.0);
/// Rotor centre of the value wheel, relative to the body's top-left.
pub const VALUE_CENTRE: (f32, f32) = (75.0, 70.5);
/// Radius of the wheel's dimple orbit.
pub const DIMPLE_RADIUS: f32 = 43.5;
/// Rotation of the wheel per detent.
pub const DEGREES_PER_STEP: f32 = 12.0;

/// Backlight colour: the page keys' sprites and the status readout colour.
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

/// One pre-rendered sprite from the handoff package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sprite {
    Background,
    KeyRest,
    KeyHover,
    KeyPressed,
    KeyWideRest,
    KeyWideHover,
    KeyWidePressed,
    KeySetupRest,
    KeySetupHover,
    KeySetupPressed,
    LitOff(Backlight),
    LitOn(Backlight),
    KnobBody,
    KnobCap,
    KnobDot,
    ValueBody,
    ValueDimple,
    StatusLedBusy,
}

impl Sprite {
    /// Every sprite the skin uses.
    pub const ALL: [Sprite; 22] = [
        Sprite::Background,
        Sprite::KeyRest,
        Sprite::KeyHover,
        Sprite::KeyPressed,
        Sprite::KeyWideRest,
        Sprite::KeyWideHover,
        Sprite::KeyWidePressed,
        Sprite::KeySetupRest,
        Sprite::KeySetupHover,
        Sprite::KeySetupPressed,
        Sprite::LitOff(Backlight::Red),
        Sprite::LitOff(Backlight::Amber),
        Sprite::LitOff(Backlight::Green),
        Sprite::LitOn(Backlight::Red),
        Sprite::LitOn(Backlight::Amber),
        Sprite::LitOn(Backlight::Green),
        Sprite::KnobBody,
        Sprite::KnobCap,
        Sprite::KnobDot,
        Sprite::ValueBody,
        Sprite::ValueDimple,
        Sprite::StatusLedBusy,
    ];

    /// The sprite's file name in the handoff package (`sprites/@1x` and `@2x`). The background is
    /// the chassis, drawn in code (see `chassis`), so its name is only a texture label.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            Sprite::Background => "chassis",
            Sprite::KeyRest => "key-rest.png",
            Sprite::KeyHover => "key-hover.png",
            Sprite::KeyPressed => "key-pressed.png",
            Sprite::KeyWideRest => "key-wide-rest.png",
            Sprite::KeyWideHover => "key-wide-hover.png",
            Sprite::KeyWidePressed => "key-wide-pressed.png",
            Sprite::KeySetupRest => "key-setup-rest.png",
            Sprite::KeySetupHover => "key-setup-hover.png",
            Sprite::KeySetupPressed => "key-setup-pressed.png",
            Sprite::LitOff(Backlight::Red) => "key-lit-red-off.png",
            Sprite::LitOff(Backlight::Amber) => "key-lit-amber-off.png",
            Sprite::LitOff(Backlight::Green) => "key-lit-green-off.png",
            Sprite::LitOn(Backlight::Red) => "key-lit-red-on.png",
            Sprite::LitOn(Backlight::Amber) => "key-lit-amber-on.png",
            Sprite::LitOn(Backlight::Green) => "key-lit-green-on.png",
            Sprite::KnobBody => "knob-body.png",
            Sprite::KnobCap => "knob-cap.png",
            Sprite::KnobDot => "knob-dot.png",
            Sprite::ValueBody => "value-body.png",
            Sprite::ValueDimple => "value-dimple.png",
            Sprite::StatusLedBusy => "status-led-busy.png",
        }
    }
}

/// One sprite placed at a logical position (its top-left, margin included).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blit {
    pub sprite: Sprite,
    pub x: f32,
    pub y: f32,
}

/// What a key looks like this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyState {
    pub hover: bool,
    pub pressed: bool,
    /// Page keys only: the lit sprite is shown.
    pub lit: bool,
}

/// The per-frame state the panel is drawn from.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub backlight: Backlight,
    pub keys: [KeyState; KEY_COUNT],
    /// Pointer angle of encoders 1 to 8, in degrees (0 is straight up).
    pub encoder_degrees: [f32; ENCODER_COUNT],
    /// Rotation of the value wheel's dimple, in degrees.
    pub dimple_degrees: f32,
    /// Whether the status LED shows the busy (amber) sprite.
    pub status_busy: bool,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            backlight: Backlight::default(),
            keys: [KeyState::default(); KEY_COUNT],
            encoder_degrees: [0.0; ENCODER_COUNT],
            dimple_degrees: 0.0,
            status_busy: false,
        }
    }
}

impl Scene {
    /// The sprites to paint, in draw order: background, setup key, encoders, page keys, the other
    /// keys, the value wheel, DEC and INC, then the busy LED. The LCD goes right after the first
    /// entry (the background).
    pub fn blits(&self, out: &mut Vec<Blit>) {
        out.push(Blit { sprite: Sprite::Background, x: 0.0, y: 0.0 });
        self.key(out, Key::Setup);
        for (i, &(x, y)) in ENCODERS.iter().enumerate() {
            encoder_blits(out, (x, y), self.encoder_degrees[i]);
        }
        for key in [Key::Mode, Key::Menu, Key::Func, Key::Transform] {
            self.key(out, key);
        }
        for key in [Key::Exit, Key::Enter, Key::Up, Key::Down, Key::Left, Key::Panic, Key::Right, Key::Bank] {
            self.key(out, key);
        }
        value_blits(out, self.dimple_degrees);
        for key in [Key::Dec, Key::Inc] {
            self.key(out, key);
        }
        if self.status_busy {
            out.push(Blit { sprite: Sprite::StatusLedBusy, x: STATUS_LED.x - MARGIN, y: STATUS_LED.y - MARGIN });
        }
    }

    fn key(&self, out: &mut Vec<Blit>, key: Key) {
        let state = self.keys[key as usize];
        let a = key.area();
        match key.kind() {
            Kind::Page => {
                let sprite = if state.lit { Sprite::LitOn(self.backlight) } else { Sprite::LitOff(self.backlight) };
                let dy = if state.pressed { PRESS_OFFSET } else { 0.0 };
                out.push(Blit { sprite, x: a.x - MARGIN, y: a.y - MARGIN + dy });
            }
            kind => {
                let (rest, hover, pressed) = match kind {
                    Kind::Wide => (Sprite::KeyWideRest, Sprite::KeyWideHover, Sprite::KeyWidePressed),
                    Kind::Small => (Sprite::KeySetupRest, Sprite::KeySetupHover, Sprite::KeySetupPressed),
                    _ => (Sprite::KeyRest, Sprite::KeyHover, Sprite::KeyPressed),
                };
                let sprite = if state.pressed {
                    pressed
                } else if state.hover {
                    hover
                } else {
                    rest
                };
                // The pressed sprites already include their 1 px offset.
                out.push(Blit { sprite, x: a.x - MARGIN, y: a.y - MARGIN });
            }
        }
    }
}

/// The sprites of one encoder whose body's top-left is `body`, pointing at `degrees`: body and dot.
/// The grey cap is not drawn (the body's own centre shows instead).
pub fn encoder_blits(out: &mut Vec<Blit>, body: (f32, f32), degrees: f32) {
    let (x, y) = body;
    out.push(Blit { sprite: Sprite::KnobBody, x: x - MARGIN, y: y - MARGIN });
    let (cx, cy) = (x + ENCODER_CENTRE.0, y + ENCODER_CENTRE.1);
    let (dx, dy) = polar(cx, cy, DOT_RADIUS, degrees);
    // The 4 px dot's element starts 2 px up and left of its centre.
    out.push(Blit { sprite: Sprite::KnobDot, x: dx - 2.0 - MARGIN, y: dy - 2.0 - MARGIN });
}

/// The value wheel's body and dimple, the dimple at `degrees`.
pub fn value_blits(out: &mut Vec<Blit>, degrees: f32) {
    out.push(Blit { sprite: Sprite::ValueBody, x: VALUE_BODY.x - MARGIN, y: VALUE_BODY.y - MARGIN });
    let (cx, cy) = (VALUE_BODY.x + VALUE_CENTRE.0, VALUE_BODY.y + VALUE_CENTRE.1);
    let (px, py) = polar(cx, cy, DIMPLE_RADIUS, degrees);
    // The 26 px dimple's element starts 13 px up and left of its centre.
    out.push(Blit { sprite: Sprite::ValueDimple, x: px - 13.0 - MARGIN, y: py - 13.0 - MARGIN });
}

/// The encoder value (0..=127) as a pointer angle in degrees.
#[must_use]
pub fn encoder_degrees(value: u8) -> f32 {
    ENCODER_MIN_DEG + (ENCODER_MAX_DEG - ENCODER_MIN_DEG) * f32::from(value) / 127.0
}

/// The point `r` away from `(cx, cy)` at `degrees` clockwise from straight up (y down).
#[must_use]
pub fn polar(cx: f32, cy: f32, r: f32, degrees: f32) -> (f32, f32) {
    let t = degrees.to_radians();
    (cx + r * t.sin(), cy - r * t.cos())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_order_follows_the_spec() {
        let mut out = Vec::new();
        Scene::default().blits(&mut out);
        assert_eq!(out[0].sprite, Sprite::Background);
        // background, setup, 8 encoders x 3, 4 page keys, 8 keys, value x 2, DEC and INC.
        assert_eq!(out.len(), 1 + 1 + 8 * 2 + 4 + 8 + 2 + 2);
        assert_eq!(out[1].sprite, Sprite::KeySetupRest);
        assert_eq!(out.last().map(|b| b.sprite), Some(Sprite::KeyWideRest));
    }

    #[test]
    fn every_sprite_has_a_unique_file_name() {
        let mut names: Vec<&str> = Sprite::ALL.iter().map(|s| s.file_name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Sprite::ALL.len());
    }

    #[test]
    fn encoder_degrees_span_the_travel() {
        assert!((encoder_degrees(0) + 135.0).abs() < 1e-4);
        assert!((encoder_degrees(127) - 135.0).abs() < 1e-4);
        assert!(encoder_degrees(64).abs() < 2.2);
    }

    #[test]
    fn polar_is_clockwise_from_up() {
        let (x, y) = polar(0.0, 0.0, 10.0, 0.0);
        assert!(x.abs() < 1e-4 && (y + 10.0).abs() < 1e-4);
        let (x, y) = polar(0.0, 0.0, 10.0, 90.0);
        assert!((x - 10.0).abs() < 1e-4 && y.abs() < 1e-4);
    }

    #[test]
    fn backlight_names_round_trip() {
        for b in [Backlight::Red, Backlight::Amber, Backlight::Green] {
            assert_eq!(Backlight::from_name(b.name()), Some(b));
        }
        assert_eq!(Backlight::from_name("blue"), None);
    }
}
