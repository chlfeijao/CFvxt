//! The editor: the V-Synth XT front panel, drawn from the handoff's sprites (see `skin`) and wired
//! to the engine.
//!
//! The LCD shows the framebuffer the engine publishes while the editor is open and takes touch. Until
//! the engine is ready and its first picture has arrived, the LCD shows a loading screen instead.
//! Keys send switch presses (press on mouse down, release on mouse up). The VALUE wheel sends dial
//! detents, encoders 1 to 8 send edit knobs. SETUP opens the package, backlight and engine numbers.
//!
//! Key map, panel rows left to right:
//! - MODE, MENU, FUNC, TRANSFORM (backlit; lit while held, the panel LED packets are not decoded)
//! - EXIT, ENTER, UP, DOWN
//! - LEFT, PANIC (all notes off), RIGHT, BANK (opens the BANK popover: BANK down and up, NUM 1 to 10)
//! - DEC, INC, and SETUP (the small key by the status strip).
//! - Encoders 1 to 4 (top row) and 5 to 8 (bottom row), above the MODE row.

use std::any::Any;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use nih_plug::prelude::{Editor, GuiContext, ParamSetter, ParentWindowHandle};
use nih_plug_egui::egui::{
    self, Align2, Color32, ColorImage, Pos2, Rect, RichText, Sense, TextureHandle, TextureOptions, Vec2,
};
use vxt_engine::{PanelInput, Stats, Status, Switch, ENGINE_RATE};

use crate::hub::{Hub, Snapshot};
use crate::skin::layout::{self, Area, Backlight, Key, KeyState, Kind, Scene, ENCODER_SIZE, SCREEN};
use crate::skin::{self, Led, Readouts, Sheet};
use crate::VxtParams;

/// LCD size in pixels, as the engine's default framebuffer.
pub const LCD_WIDTH: usize = 320;
pub const LCD_HEIGHT: usize = 240;
/// The last LCD column and row, as the float bounds the pen position is clamped to.
const LCD_MAX_X: f32 = 319.0;
const LCD_MAX_Y: f32 = 239.0;

/// The analog channels of the front-panel model (`machine::panel::ANALOG_CHANNELS`).
const ADC_CHANNELS: usize = 32;
/// The channel the system OS waits for at boot (`machine::panel::BOOT_CHANNEL`). Kept at its
/// power-on value.
const ADC_BOOT_CHANNEL: usize = 0x0B;
/// Power-on value of every other analog channel (`machine::panel`'s reset value).
const ADC_RESET: u16 = 0x200;
/// Largest 10-bit analog value.
const ADC_MAX: u16 = 0x3FF;

/// The edit knobs the engine takes, numbered 0..8 (the panel's encoders 1 to 8).
const KNOB_COUNT: usize = 8;
/// Largest knob value (7 bits).
const KNOB_MAX: u8 = 127;
/// Value a knob starts at. Nothing is sent until a knob is turned.
const KNOB_START: u8 = 64;
/// Pixels of drag (or points of scroll) per knob step.
const KNOB_STEP: f32 = 2.0;
/// Pixels of drag, or points of scroll, per value step of the dial.
const DIAL_STEP: f32 = 8.0;
/// Most dial steps one frame may send, so a fast fling cannot queue seconds of taps.
const DIAL_STEPS_PER_FRAME: f32 = 16.0;

/// The switches of the BANK popover's NUM keys, 1 to 10.
const NUM_SWITCHES: [Switch; 10] = [
    Switch::Num1,
    Switch::Num2,
    Switch::Num3,
    Switch::Num4,
    Switch::Num5,
    Switch::Num6,
    Switch::Num7,
    Switch::Num8,
    Switch::Num9,
    Switch::Num10,
];

const BG: Color32 = Color32::from_rgb(0x17, 0x19, 0x1d);
const PANEL: Color32 = Color32::from_rgb(0x22, 0x25, 0x2b);
const TEXT: Color32 = Color32::from_rgb(0xd8, 0xdb, 0xe0);
const MUTED: Color32 = Color32::from_rgb(0x80, 0x86, 0x90);
const PILL_READY: Color32 = Color32::from_rgb(0x2e, 0x6e, 0x4a);
const PILL_BUSY: Color32 = Color32::from_rgb(0x8a, 0x5f, 0x1a);
const PILL_ERROR: Color32 = Color32::from_rgb(0x8c, 0x2c, 0x2c);
const PILL_IDLE: Color32 = Color32::from_rgb(0x3a, 0x3f, 0x47);

/// The package file dialog's future. `Send` so the editor state can cross threads.
type PickFuture = Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>;

/// Editor state. Kept by the plugin's editor for as long as the plugin lives, so the controls
/// keep their values between openings.
pub struct State {
    hub: Arc<Hub>,
    params: Arc<VxtParams>,
    /// The panel's sprites as textures. Uploaded by [`build`] when the editor opens.
    sheet: Option<Sheet>,
    /// The backlight colour, saved in the plugin state.
    backlight: Backlight,
    /// Whether the SETUP and BANK popovers are open.
    setup_open: bool,
    bank_open: bool,
    /// The LCD texture of the current window. Recreated by [`build`].
    lcd: Option<TextureHandle>,
    /// The framebuffer last uploaded to `lcd`.
    lcd_shown: Vec<u32>,
    /// Analog channel values the sliders show.
    adc: [u16; ADC_CHANNELS],
    /// Engine generation the panel state was last sent to.
    adc_generation: u64,
    /// The pen on the LCD: whether a press started there, and the pixel last sent.
    pen_active: bool,
    pen: Option<(u16, u16)>,
    /// The switch whose button is held down, if any.
    held_switch: Option<Switch>,
    /// Dial drag or scroll not yet turned into steps, and the dial's net steps (for the dimple).
    dial_drag: f32,
    dial_turn: i32,
    /// The edit knobs' values (0..=127, shown on the encoder pointers), and each knob's drag or
    /// scroll not yet turned into steps.
    knobs: [u8; KNOB_COUNT],
    knob_drag: [f32; KNOB_COUNT],
    /// Stats at the last rate sample, and the rates derived from the two.
    last_stats: Option<(Instant, Stats)>,
    speed: Option<f64>,
    cpu_load: Option<f64>,
    /// The package file dialog while it is open. Polled once per frame, never blocked on.
    pending_pick: Mutex<Option<PickFuture>>,
    /// The package path typed or pasted into the SETUP popover.
    package_text: String,
}

impl State {
    /// State for an editor of `hub`'s engine, with the panel at its power-on values.
    #[must_use]
    pub fn new(hub: Arc<Hub>, params: Arc<VxtParams>) -> Self {
        let mut adc = [ADC_RESET; ADC_CHANNELS];
        adc[ADC_BOOT_CHANNEL] = 0;
        let backlight = params
            .backlight
            .lock()
            .ok()
            .and_then(|name| Backlight::from_name(&name))
            .unwrap_or_default();
        Self {
            hub,
            params,
            sheet: None,
            backlight,
            setup_open: false,
            bank_open: false,
            lcd: None,
            lcd_shown: Vec::new(),
            adc,
            adc_generation: 0,
            pen_active: false,
            pen: None,
            held_switch: None,
            dial_drag: 0.0,
            dial_turn: 0,
            knobs: [KNOB_START; KNOB_COUNT],
            knob_drag: [0.0; KNOB_COUNT],
            last_stats: None,
            speed: None,
            cpu_load: None,
            pending_pick: Mutex::new(None),
            package_text: String::new(),
        }
    }

    /// The LCD as the texture data the editor uploads: `0x00RRGGBB` pixels to opaque colours. A
    /// short framebuffer is padded with black.
    #[must_use]
    pub fn lcd_image(framebuffer: &[u32]) -> ColorImage {
        let pixels = (0..LCD_WIDTH * LCD_HEIGHT)
            .map(|i| {
                let [_, r, g, b] = framebuffer.get(i).copied().unwrap_or(0).to_be_bytes();
                Color32::from_rgb(r, g, b)
            })
            .collect();
        ColorImage { size: [LCD_WIDTH, LCD_HEIGHT], pixels }
    }
}

/// Window construction, run each time the editor opens. Sets the theme and the fonts, uploads the
/// panel's sprites and creates the LCD texture.
pub fn build(ctx: &egui::Context, state: &mut State) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    ctx.set_visuals(visuals);
    ctx.set_fonts(skin::fonts());
    state.sheet = match Sheet::load(ctx) {
        Ok(sheet) => Some(sheet),
        Err(e) => {
            log::error!("panel skin did not load: {e}");
            None
        }
    };
    let black = ColorImage::new([LCD_WIDTH, LCD_HEIGHT], Color32::BLACK);
    state.lcd = Some(ctx.load_texture("vxt-lcd", black, TextureOptions::NEAREST));
    state.lcd_shown.clear();
}

/// Per-frame update: the host's repaint loop calls this with the window's context.
pub fn update(ctx: &egui::Context, _setter: &ParamSetter, state: &mut State) {
    draw(ctx, state);
}

/// Draw one frame. Public so a test can run it without a window.
pub fn draw(ctx: &egui::Context, state: &mut State) {
    resend_panel_state(state);
    poll_choose_package(ctx, state);
    refresh_lcd(ctx, state);
    sample_rates(state);
    let snap = state.hub.snapshot();

    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(BG)).show(ctx, |ui| panel(ui, state, &snap));
    setup_window(ctx, state, &snap);
    bank_window(ctx, state);
}

/// Send the panel state to the engine when the engine has been replaced. A new engine boots with
/// the panel at power-on values, so the sliders' values are sent again.
fn resend_panel_state(state: &mut State) {
    let generation = state.hub.generation();
    if generation == state.adc_generation {
        return;
    }
    state.adc_generation = generation;
    // The new engine's picture is not the old one: the loading screen shows until it arrives.
    state.lcd_shown.clear();
    for (ch, &value) in state.adc.iter().enumerate() {
        if ch != ADC_BOOT_CHANNEL {
            send_analog(&state.hub, ch, value);
        }
    }
}

/// Send one analog channel to the panel model. Channels are 0..32, so the conversion always fits.
fn send_analog(hub: &Hub, ch: usize, value: u16) {
    if let Ok(ch) = u8::try_from(ch) {
        hub.panel_input(PanelInput::Analog { ch, value });
    }
}

/// Upload the engine's latest framebuffer when it changed.
fn refresh_lcd(ctx: &egui::Context, state: &mut State) {
    let Some(framebuffer) = state.hub.framebuffer() else {
        return;
    };
    if framebuffer == state.lcd_shown {
        return;
    }
    let image = State::lcd_image(&framebuffer);
    match state.lcd.as_mut() {
        Some(texture) => texture.set(image, TextureOptions::NEAREST),
        None => state.lcd = Some(ctx.load_texture("vxt-lcd", image, TextureOptions::NEAREST)),
    }
    state.lcd_shown = framebuffer;
}

/// Speed and CPU load, sampled from the engine's counters about twice a second.
#[allow(clippy::cast_precision_loss, reason = "counters stay far below 2^52 in a session")]
fn sample_rates(state: &mut State) {
    let Some(now_stats) = state.hub.snapshot().stats else {
        state.last_stats = None;
        state.speed = None;
        state.cpu_load = None;
        return;
    };
    let now = Instant::now();
    match state.last_stats {
        Some((at, prev)) => {
            let wall = now.duration_since(at).as_secs_f64();
            if wall >= 0.5 {
                let frames = now_stats.produced_frames.saturating_sub(prev.produced_frames);
                let busy = now_stats.worker_busy_nanos.saturating_sub(prev.worker_busy_nanos);
                state.speed = Some(frames as f64 / ENGINE_RATE / wall);
                state.cpu_load = Some(busy as f64 / 1e9 / wall);
                state.last_stats = Some((now, now_stats));
            }
        }
        None => state.last_stats = Some((now, now_stats)),
    }
}

/// The status pill's text and fill for a snapshot (shown in the SETUP popover).
fn status_pill(snap: &Snapshot) -> (String, Color32) {
    if let Some(error) = &snap.error {
        return (format!("Error: {error}"), PILL_ERROR);
    }
    match &snap.status {
        None if snap.package.is_none() => ("No package".into(), PILL_IDLE),
        None | Some(Status::Starting) => ("Starting".into(), PILL_BUSY),
        Some(Status::LoadingSnapshot) => ("Loading snapshot".into(), PILL_BUSY),
        Some(Status::Booting { percent }) => (format!("Booting {percent:.0}%"), PILL_BUSY),
        Some(Status::Ready { .. }) => ("Ready".into(), PILL_READY),
        Some(Status::Failed(message)) => (format!("Error: {message}"), PILL_ERROR),
    }
}

fn pill(ui: &mut egui::Ui, text: &str, fill: Color32) {
    let shown: String = text.chars().take(90).collect();
    let response = egui::Frame::NONE
        .fill(fill)
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| ui.label(RichText::new(shown).small().color(Color32::WHITE)))
        .response;
    if text.chars().count() > 90 {
        response.on_hover_text(text);
    }
}

/// The panel's screen area, in the window's coordinates.
fn screen_rect(origin: Pos2) -> Rect {
    area_rect(origin, SCREEN)
}

fn area_rect(origin: Pos2, area: Area) -> Rect {
    Rect::from_min_size(origin + Vec2::new(area.x, area.y), Vec2::new(area.w, area.h))
}

/// An interaction over `area` of the panel, with an id made from `salt`.
fn hit(ui: &mut egui::Ui, origin: Pos2, area: Area, salt: impl std::hash::Hash) -> egui::Response {
    let id = ui.id().with(salt);
    ui.interact(area_rect(origin, area), id, Sense::click_and_drag())
}

/// The whole panel: its keys, encoders, value wheel, LCD and status strip, in one fixed window.
/// Input comes first, then the scene is painted from the states it produced.
fn panel(ui: &mut egui::Ui, state: &mut State, snap: &Snapshot) {
    let ctx = ui.ctx().clone();
    let pixels_per_point = ctx.pixels_per_point();
    let origin = ui.max_rect().min;
    let mut scene = Scene { backlight: state.backlight, ..Scene::default() };

    for key in Key::ALL {
        let response = hit(ui, origin, key.area(), ("key", key as u8));
        let down = response.is_pointer_button_down_on();
        scene.keys[key as usize] = KeyState {
            hover: response.hovered(),
            pressed: down,
            lit: key.kind() == Kind::Page && down,
        };
        if let Some(switch) = key_switch(key) {
            sync_switch(state, switch, down);
        }
        match key {
            Key::Setup if response.clicked() => state.setup_open = !state.setup_open,
            Key::Bank if response.clicked() => state.bank_open = !state.bank_open,
            Key::Panic if response.clicked() => state.hub.request_all_notes_off(),
            Key::Dec if response.clicked() => state.dial_turn -= 1,
            Key::Inc if response.clicked() => state.dial_turn += 1,
            _ => {}
        }
        response.on_hover_text(key_hint(key));
    }

    for knob in 0..layout::ENCODER_COUNT {
        let (x, y) = layout::ENCODERS[knob];
        let response = hit(ui, origin, Area::new(x, y, ENCODER_SIZE, ENCODER_SIZE), ("encoder", knob));
        turn_knob(ui, state, knob, &response);
        scene.encoder_degrees[knob] = layout::encoder_degrees(state.knobs[knob]);
        response.on_hover_text(format!("Edit knob {}: drag up or right, or scroll up, to turn it up.", knob + 1));
    }

    let value = hit(ui, origin, layout::VALUE_BODY, "value");
    turn_dial(ui, state, &value);
    value.on_hover_text(
        "VALUE dial: drag up or right, or scroll up, to step the patch number up; down or left to step it down.",
    );
    scene.dimple_degrees = dimple_degrees(state.dial_turn);

    let (led, word) = skin::state_of(snap);
    scene.status_busy = led == Led::Busy;
    // The loading screen replaces the LCD until the engine is ready and its first picture is in.
    let loading = skin::loading_of(snap, !state.lcd_shown.is_empty());

    // The LCD takes touch. Its input is handled before the painting below borrows the state.
    let lcd = hit(ui, origin, SCREEN, "lcd");
    update_pen(ui, state, &lcd, screen_rect(origin));

    let mut blits = Vec::new();
    scene.blits(&mut blits);
    let painter = ui.painter();
    match state.sheet.as_ref() {
        Some(sheet) => {
            for (i, blit) in blits.iter().enumerate() {
                skin::paint_blit(painter, sheet, pixels_per_point, origin, blit);
                if i == 0 {
                    match &loading {
                        Some(view) => skin::draw_loading(painter, screen_rect(origin), view, state.backlight),
                        None => draw_lcd(painter, state, origin),
                    }
                }
            }
        }
        None => {
            painter.text(
                origin + Vec2::new(40.0, 40.0),
                egui::Align2::LEFT_TOP,
                "The panel skin did not load. See the log; the SETUP popover still works.",
                egui::FontId::proportional(14.0),
                TEXT,
            );
        }
    }
    let readouts = readouts(state, snap, word);
    skin::draw_status(painter, origin, led, &readouts, state.backlight);
}

/// The status strip's readouts for a snapshot.
fn readouts(state: &State, snap: &Snapshot, word: &'static str) -> Readouts {
    let ready = matches!(snap.status, Some(Status::Ready { .. }));
    let speed = match state.speed.filter(|_| ready) {
        Some(s) => format!("{s:.1}\u{00D7}"),
        None => "\u{2013}".into(),
    };
    let dropouts = snap.stats.map_or(0, |s| s.underrun_calls);
    Readouts {
        state: word,
        speed,
        dropouts: dropouts.to_string(),
        latency: format!("{:.1} ms", state.hub.latency_ms()),
    }
}

/// The LCD texture on the screen area.
fn draw_lcd(painter: &egui::Painter, state: &State, origin: Pos2) {
    if let Some(texture) = &state.lcd {
        painter.image(
            texture.id(),
            screen_rect(origin),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

/// The LCD pixel under a screen offset `offset` (logical points, 2 per pixel), clamped to the LCD.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..size before the cast")]
fn lcd_pixel(offset: f32, max: f32) -> u16 {
    (offset / 2.0).floor().clamp(0.0, max) as u16
}

/// Send the pen to the engine: down at the pixel under the pointer while the press started on the
/// LCD, moved as the pointer moves, and lifted on release. Only changes are sent.
fn update_pen(ui: &egui::Ui, state: &mut State, response: &egui::Response, lcd_rect: Rect) {
    let (held, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
    if !held {
        if state.pen_active {
            state.pen_active = false;
            state.pen = None;
            state.hub.panel_input(PanelInput::Touch { x: 0, y: 0, down: false });
        }
        return;
    }
    if !state.pen_active && !response.is_pointer_button_down_on() {
        return;
    }
    let Some(pos) = pointer else {
        return;
    };
    state.pen_active = true;
    let x = lcd_pixel(pos.x - lcd_rect.left(), LCD_MAX_X);
    let y = lcd_pixel(pos.y - lcd_rect.top(), LCD_MAX_Y);
    if state.pen != Some((x, y)) {
        state.pen = Some((x, y));
        state.hub.panel_input(PanelInput::Touch { x, y, down: true });
    }
}

/// The engine switch a key sends, if it is a switch. PANIC, BANK and SETUP are not switches.
fn key_switch(key: Key) -> Option<Switch> {
    match key {
        Key::Mode => Some(Switch::Mode),
        Key::Menu => Some(Switch::Menu),
        Key::Func => Some(Switch::KeyFunc),
        Key::Transform => Some(Switch::Transform),
        Key::Exit => Some(Switch::Exit),
        Key::Enter => Some(Switch::Enter),
        Key::Up => Some(Switch::Up),
        Key::Down => Some(Switch::Down),
        Key::Left => Some(Switch::Left),
        Key::Right => Some(Switch::Right),
        Key::Dec => Some(Switch::Dec),
        Key::Inc => Some(Switch::Inc),
        Key::Panic | Key::Bank | Key::Setup => None,
    }
}

/// The hover text of a key.
fn key_hint(key: Key) -> &'static str {
    match key {
        Key::Mode => "MODE: opens the MODE menu. EXIT closes it.",
        Key::Menu => "MENU: opens the menu page. Press again, or EXIT, to close it.",
        Key::Func => "FUNC (KEY FUNC): toggles the NUMERIC and PALETTE pages.",
        Key::Transform => "TRANSFORM (TRANSFRM): firmware name TRANSFRM, opens the Live Switching screen.",
        Key::Exit => "EXIT: closes the PATCH List and the menus.",
        Key::Enter => "ENTER: opens the PATCH List; in the List, selects the cursor patch.",
        Key::Up => "UP: the PATCH List cursor; repeats while held.",
        Key::Down => "DOWN: the PATCH List cursor; repeats while held.",
        Key::Left => "LEFT: the PATCH List column; repeats while held.",
        Key::Right => "RIGHT: the PATCH List column; repeats while held.",
        Key::Panic => "PANIC: all notes off, releases every held note.",
        Key::Bank => "BANK: opens the bank popover (BANK down and up, NUM 1 to 10).",
        Key::Dec => "DEC: one step down on the patch number; repeats while held.",
        Key::Inc => "INC: one step up on the patch number; repeats while held.",
        Key::Setup => "SETUP: package, backlight colour and the engine's numbers.",
    }
}

/// Press or release a switch on the engine. Only one switch is held at a time: pressing another
/// releases the first. Repeat keys keep repeating while held.
fn sync_switch(state: &mut State, switch: Switch, down: bool) {
    if down {
        if state.held_switch != Some(switch) {
            if let Some(previous) = state.held_switch.take() {
                state.hub.panel_input(PanelInput::Switch { switch: previous, down: false });
            }
            state.held_switch = Some(switch);
            state.hub.panel_input(PanelInput::Switch { switch, down: true });
        }
    } else if state.held_switch == Some(switch) {
        state.held_switch = None;
        state.hub.panel_input(PanelInput::Switch { switch, down: false });
    }
}

/// The dimple's angle: one wheel step is [`layout::DEGREES_PER_STEP`].
#[allow(clippy::cast_precision_loss, reason = "the turn is a few detents; far below 2^24")]
fn dimple_degrees(turn: i32) -> f32 {
    turn as f32 * layout::DEGREES_PER_STEP
}

/// The value dial. Dragging right or up, or scrolling up, turns it one detent per [`DIAL_STEP`] pixels
/// or points; dragging left or down, or scrolling down, turns it the other way. Each detent is one
/// encoder packet, so the patch number moves by one per detent.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "the step count is clamped to +-DIAL_STEPS_PER_FRAME before the cast; the turn is small")]
fn turn_dial(ui: &mut egui::Ui, state: &mut State, response: &egui::Response) {
    if response.dragged() {
        let d = response.drag_delta();
        state.dial_drag += d.x - d.y;
    }
    if response.hovered() {
        let scroll = ui.input_mut(|i| std::mem::replace(&mut i.smooth_scroll_delta, Vec2::ZERO));
        state.dial_drag += scroll.y;
    }
    if response.drag_stopped() {
        state.dial_drag = 0.0;
    }
    let steps = (state.dial_drag / DIAL_STEP).trunc().clamp(-DIAL_STEPS_PER_FRAME, DIAL_STEPS_PER_FRAME);
    if steps != 0.0 {
        state.dial_drag -= steps * DIAL_STEP;
        state.hub.panel_input(PanelInput::Dial { steps: steps as i8 });
        state.dial_turn += steps as i32;
    }
}

/// Edit knob `knob` (0..8, the panel's knob `knob + 1`). Dragging up or right, or scrolling up, turns
/// it up; the value is 0..=127 and a packet is sent only when it changes.
#[allow(clippy::cast_possible_truncation, reason = "the knob index is below KNOB_COUNT, which fits in u8")]
fn turn_knob(ui: &mut egui::Ui, state: &mut State, knob: usize, response: &egui::Response) {
    if response.dragged() {
        let d = response.drag_delta();
        state.knob_drag[knob] += d.x - d.y;
    }
    if response.hovered() {
        let scroll = ui.input_mut(|i| std::mem::replace(&mut i.smooth_scroll_delta, Vec2::ZERO));
        state.knob_drag[knob] += scroll.y;
    }
    if response.drag_stopped() {
        state.knob_drag[knob] = 0.0;
    }
    let steps = (state.knob_drag[knob] / KNOB_STEP).trunc().clamp(-64.0, 64.0);
    if steps != 0.0 {
        state.knob_drag[knob] -= steps * KNOB_STEP;
        let value = knob_after(state.knobs[knob], steps as i32);
        if value != state.knobs[knob] {
            state.knobs[knob] = value;
            state.hub.panel_input(PanelInput::Knob { knob: knob as u8, value });
        }
    }
}

/// The knob value `steps` steps from `value`, kept to the 7-bit range.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=KNOB_MAX before the cast")]
fn knob_after(value: u8, steps: i32) -> u8 {
    (i32::from(value) + steps).clamp(0, i32::from(KNOB_MAX)) as u8
}

/// The SETUP popover: the package, the backlight colour, the engine's numbers and the analog
/// channels.
fn setup_window(ctx: &egui::Context, state: &mut State, snap: &Snapshot) {
    let mut open = state.setup_open;
    egui::Window::new("Setup")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::LEFT_TOP, Vec2::new(60.0, 60.0))
        .show(ctx, |ui| setup_contents(ui, state, snap));
    state.setup_open = open;
}

fn setup_contents(ui: &mut egui::Ui, state: &mut State, snap: &Snapshot) {
    ui.label(RichText::new("VXT Emulator").size(16.0).strong().color(TEXT));
    if let Some(note) = state.hub.restore_note() {
        ui.label(RichText::new(note).small().color(TEXT));
    }
    let (text, fill) = status_pill(snap);
    pill(ui, &text, fill);
    ui.separator();

    ui.horizontal(|ui| {
        let name = snap.package.as_deref().and_then(Path::file_name).map_or_else(
            || "No package chosen".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        let label = ui.label(RichText::new(name).color(TEXT));
        if let Some(path) = &snap.package {
            label.on_hover_text(path.display().to_string());
        }
        let picking = lock_pick(state).is_some();
        let label = if picking { "Choosing\u{2026}" } else { "Choose package\u{2026}" };
        if ui.add_enabled(!picking, egui::Button::new(label)).clicked() {
            start_choose_package(state);
        }
    });
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(&mut state.package_text)
            .hint_text("or paste the path to the package ZIP")
            .desired_width(360.0);
        ui.add(field);
        if ui.button("Use path").clicked() {
            let typed = state.package_text.trim().trim_matches(['"', '\'']).to_owned();
            if !typed.is_empty() {
                apply_package(state, Path::new(&typed));
            }
        }
    });
    ui.separator();

    ui.horizontal(|ui| {
        ui.label(RichText::new("Backlight").color(TEXT));
        let before = state.backlight;
        egui::ComboBox::from_id_salt("backlight").selected_text(state.backlight.name()).show_ui(ui, |ui| {
            for colour in [Backlight::Red, Backlight::Amber, Backlight::Green] {
                ui.selectable_value(&mut state.backlight, colour, colour.name());
            }
        });
        if state.backlight != before
            && let Ok(mut saved) = state.params.backlight.lock()
        {
            state.backlight.name().clone_into(&mut saved);
        }
    });
    ui.separator();

    let ready = matches!(snap.status, Some(Status::Ready { .. }));
    let speed = match state.speed.filter(|_| ready) {
        Some(s) => format!("{s:.2}\u{00D7}"),
        None => "\u{2013}".into(),
    };
    let load = match state.cpu_load.filter(|_| ready) {
        Some(l) => format!("{:.0}%", l * 100.0),
        None => "\u{2013}".into(),
    };
    let (dropouts, frames) = snap.stats.map_or((0, 0), |s| (s.underrun_calls, s.underrun_frames));
    ui.label(RichText::new(format!("Speed {speed}")).small().color(MUTED));
    ui.label(RichText::new(format!("Engine CPU {load}")).small().color(MUTED));
    ui.label(RichText::new(format!("Dropouts {dropouts} ({frames} frames)")).small().color(MUTED));
    ui.label(RichText::new(format!("Latency {:.1} ms", state.hub.latency_ms())).small().color(MUTED));
    ui.separator();
    adc_section(ui, state);
}

/// The BANK popover: BANK down and up, and NUM 1 to 10 (the palette keys).
fn bank_window(ctx: &egui::Context, state: &mut State) {
    let mut open = state.bank_open;
    egui::Window::new("Bank")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -20.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                popover_switch(ui, state, "BANK \u{25BC}", Switch::BankDown, "BANK down: bank down by 10 patches.");
                popover_switch(ui, state, "BANK \u{25B2}", Switch::BankUp, "BANK up: bank up by 10 patches.");
            });
            ui.label(RichText::new("NUM 1 to 10 (PALETTE page)").small().color(MUTED));
            ui.horizontal_wrapped(|ui| {
                for (i, switch) in NUM_SWITCHES.into_iter().enumerate() {
                    let label = if i == 9 { "0".to_owned() } else { (i + 1).to_string() };
                    popover_switch(ui, state, &label, switch, "Loads the patch shown on this tile of the PALETTE page.");
                }
            });
        });
    state.bank_open = open;
}

/// A popover key that sends a switch while it is held.
fn popover_switch(ui: &mut egui::Ui, state: &mut State, label: &str, switch: Switch, hint: &str) {
    let response = ui.add(egui::Button::new(label).min_size(Vec2::new(56.0, 30.0)));
    sync_switch(state, switch, response.is_pointer_button_down_on());
    response.on_hover_text(hint);
}

/// The analog channels, collapsed by default. Each slider sends its value to the panel model.
fn adc_section(ui: &mut egui::Ui, state: &mut State) {
    egui::CollapsingHeader::new("Analog channels (raw 10-bit ADC)").default_open(false).show(ui, |ui| {
        ui.label(
            RichText::new("Values the panel model reports to the system OS. The function of each channel is not mapped yet.")
                .small()
                .color(MUTED),
        );
        egui::Grid::new("adc-grid").num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
            for ch in 0..ADC_CHANNELS {
                let boot = ch == ADC_BOOT_CHANNEL;
                let slider = egui::Slider::new(&mut state.adc[ch], 0..=ADC_MAX).text(format!("ch {ch:02}"));
                let response = ui.add_enabled(!boot, slider);
                let response = if boot {
                    response.on_disabled_hover_text("Boot channel: the system OS waits for it, so it stays at 0.")
                } else {
                    response
                };
                if response.changed() {
                    send_analog(&state.hub, ch, state.adc[ch]);
                }
                if ch % 4 == 3 {
                    ui.end_row();
                }
            }
        });
    });
}

/// Start the package file dialog. It is asynchronous: the future is polled once per frame by
/// [`poll_choose_package`], so no nested event loop runs inside the egui draw callback (a modal
/// `NSOpenPanel` there re-enters baseview and panics with `RefCell already borrowed`).
fn start_choose_package(state: &mut State) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose your V-Synth XT OS package")
        .add_filter("V-Synth OS package (ZIP)", &["zip"]);
    *lock_pick(state) = Some(Box::pin(dialog.pick_file()));
}

/// The pending dialog slot. A poisoned lock still holds a valid slot, so its contents are used.
fn lock_pick(state: &State) -> std::sync::MutexGuard<'_, Option<PickFuture>> {
    state.pending_pick.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Poll the open file dialog without blocking. A finished dialog with a choice applies it.
/// While the dialog is open the frame is asked to repaint, so the poll keeps running.
fn poll_choose_package(ctx: &egui::Context, state: &mut State) {
    let mut slot = lock_pick(state);
    let Some(future) = slot.as_mut() else {
        return;
    };
    let mut cx = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut cx) {
        Poll::Ready(picked) => {
            *slot = None;
            drop(slot);
            if let Some(handle) = picked {
                apply_package(state, handle.path());
            }
        }
        Poll::Pending => {
            drop(slot);
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

/// Save the package path in the plugin state and restart the engine on it.
fn apply_package(state: &mut State, path: &Path) {
    if let Ok(mut saved) = state.params.package_path.lock() {
        *saved = path.to_string_lossy().into_owned();
    }
    state.package_text = path.to_string_lossy().into_owned();
    state.hub.set_package(path);
}

/// Wraps the egui editor so the engine publishes its framebuffer only while a window is open, and
/// pins the window to the panel's fixed size.
pub struct Monitor {
    inner: Box<dyn Editor>,
    hub: Arc<Hub>,
    editor_state: Arc<nih_plug_egui::EguiState>,
}

impl Monitor {
    #[must_use]
    pub fn new(inner: Box<dyn Editor>, hub: Arc<Hub>, editor_state: Arc<nih_plug_egui::EguiState>) -> Self {
        Self { inner, hub, editor_state }
    }
}

impl Editor for Monitor {
    fn spawn(&self, parent: ParentWindowHandle, context: Arc<dyn GuiContext>) -> Box<dyn Any + Send> {
        // The window opens at the size the inner editor reads from its state, so pin that first.
        crate::pin_editor_size(&self.editor_state);
        let window = self.inner.spawn(parent, context);
        self.hub.set_framebuffer_wanted(true);
        Box::new(OpenWindow { _window: window, hub: Arc::clone(&self.hub) })
    }

    /// Always the panel's fixed size, in logical points: the host is never told another one.
    fn size(&self) -> (u32, u32) {
        crate::EDITOR_SIZE
    }

    /// On macOS the system scales the window, so the host's scale factor is refused: a stored
    /// factor would make the window open at a multiple of the panel's size. Elsewhere it is passed
    /// on, and the window and the host both use physical pixels as the editor describes.
    fn set_scale_factor(&self, factor: f32) -> bool {
        if cfg!(target_os = "macos") {
            return false;
        }
        self.inner.set_scale_factor(factor)
    }

    fn param_value_changed(&self, id: &str, normalized_value: f32) {
        self.inner.param_value_changed(id, normalized_value);
    }

    fn param_modulation_changed(&self, id: &str, modulation_offset: f32) {
        self.inner.param_modulation_changed(id, modulation_offset);
    }

    fn param_values_changed(&self) {
        self.inner.param_values_changed();
    }
}

/// The open window. Dropping it turns the framebuffer publishing off.
struct OpenWindow {
    _window: Box<dyn Any + Send>,
    hub: Arc<Hub>,
}

impl Drop for OpenWindow {
    fn drop(&mut self) {
        self.hub.set_framebuffer_wanted(false);
        // Closing the panel is a natural point to save: take the state now, off this thread.
        self.hub.save_soon();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let hub = Arc::new(Hub::new());
        let params = VxtParams {
            package_path: std::sync::Mutex::new(String::new()),
            backlight: std::sync::Mutex::new(String::new()),
            editor_state: nih_plug_egui::EguiState::from_size(crate::EDITOR_SIZE.0, crate::EDITOR_SIZE.1),
            machine_state: crate::state::MachineState::new(Arc::clone(&hub)),
        };
        State::new(hub, Arc::new(params))
    }

    #[test]
    fn knob_values_step_and_stop_at_the_ends_of_the_range() {
        assert_eq!(knob_after(64, 1), 65);
        assert_eq!(knob_after(64, -3), 61);
        assert_eq!(knob_after(126, 5), KNOB_MAX);
        assert_eq!(knob_after(2, -9), 0);
        assert_eq!(knob_after(KNOB_START, 0), KNOB_START);
    }

    #[test]
    fn dimple_turns_twelve_degrees_per_detent() {
        assert!(dimple_degrees(0).abs() < 1e-6);
        assert!((dimple_degrees(1) - 12.0).abs() < 1e-6);
        assert!((dimple_degrees(-2) + 24.0).abs() < 1e-6);
    }

    #[test]
    fn lcd_pixels_are_rgb_from_the_framebuffer_word() {
        let mut fb = vec![0u32; LCD_WIDTH * LCD_HEIGHT];
        fb[0] = 0x00FF_8000;
        fb[LCD_WIDTH * LCD_HEIGHT - 1] = 0x0012_3456;
        let image = State::lcd_image(&fb);
        assert_eq!(image.size, [LCD_WIDTH, LCD_HEIGHT]);
        assert_eq!(image.pixels[0], Color32::from_rgb(255, 128, 0));
        assert_eq!(image.pixels[LCD_WIDTH * LCD_HEIGHT - 1], Color32::from_rgb(0x12, 0x34, 0x56));
    }

    #[test]
    fn short_framebuffer_is_padded_with_black() {
        let image = State::lcd_image(&[0x00FF_FFFF]);
        assert_eq!(image.pixels[0], Color32::WHITE);
        assert_eq!(image.pixels[1], Color32::BLACK);
        assert_eq!(image.pixels.len(), LCD_WIDTH * LCD_HEIGHT);
    }

    #[test]
    fn power_on_panel_values_match_the_model() {
        let s = state();
        assert_eq!(s.adc[ADC_BOOT_CHANNEL], 0);
        assert!(s.adc.iter().enumerate().all(|(ch, &v)| ch == ADC_BOOT_CHANNEL || v == ADC_RESET));
    }

    #[test]
    fn backlight_is_restored_from_the_saved_setting() {
        let hub = Arc::new(Hub::new());
        let params = VxtParams {
            package_path: std::sync::Mutex::new(String::new()),
            backlight: std::sync::Mutex::new("green".into()),
            editor_state: nih_plug_egui::EguiState::from_size(crate::EDITOR_SIZE.0, crate::EDITOR_SIZE.1),
            machine_state: crate::state::MachineState::new(Arc::clone(&hub)),
        };
        assert_eq!(State::new(hub, Arc::new(params)).backlight, Backlight::Green);
        assert_eq!(state().backlight, Backlight::Red);
    }

    #[test]
    fn every_key_has_a_hint_and_only_switch_keys_send_switches() {
        for key in Key::ALL {
            assert!(!key_hint(key).is_empty());
        }
        assert_eq!(key_switch(Key::Panic), None);
        assert_eq!(key_switch(Key::Bank), None);
        assert_eq!(key_switch(Key::Setup), None);
        assert_eq!(key_switch(Key::Func), Some(Switch::KeyFunc));
    }

    #[test]
    fn one_headless_frame_runs_and_uploads_the_panel() {
        let ctx = egui::Context::default();
        let mut s = state();
        let mut built = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            if !built {
                build(ctx, &mut s);
                built = true;
            }
            draw(ctx, &mut s);
        });
        // No engine runs in this test, so the LCD keeps the black texture that `build` made.
        let lcd = s.lcd.as_ref().expect("build creates the LCD texture");
        assert_eq!(lcd.size(), [LCD_WIDTH, LCD_HEIGHT]);
        assert!(s.lcd_shown.is_empty());
        assert!(s.sheet.is_some(), "the panel skin loads");
    }

    #[test]
    fn pill_text_for_a_missing_package_and_errors() {
        let none = Snapshot { package: None, status: None, error: None, stats: None };
        assert_eq!(status_pill(&none).0, "No package");
        let failed = Snapshot {
            package: None,
            status: Some(Status::Failed("bad zip".into())),
            error: None,
            stats: None,
        };
        assert_eq!(status_pill(&failed).0, "Error: bad zip");
        let booting = Snapshot {
            package: None,
            status: Some(Status::Booting { percent: 42.4 }),
            error: None,
            stats: None,
        };
        assert_eq!(status_pill(&booting).0, "Booting 42%");
    }
}
