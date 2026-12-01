//! High-level model of the V-Synth front-panel microcontroller.
//!
//! The main CPU talks to the panel MCU over SCIF channel 2 (host to panel bytes land in
//! `Sh7750::scif_out`; panel to host bytes are injected with `Sh7750::serial_rx_push`). The
//! protocol is MIDI-like: 4-byte packets whose first byte has bit 7 set and whose three data
//! bytes have bit 7 clear.
//!
//! Panel to host messages modelled here:
//!
//! - `B5 ch lo hi`: analog channel report, value `((hi & 0x0F) << 6) | (lo & 0x3F)` (10 bit).
//!   The XT system OS blocks at boot until it receives channel `0x0B`.
//! - `B2 idx lo hi`: status table entry `idx`, value `lo | (hi << 4)` (8 bit).
//!
//! Touch screen (reverse engineered from sys202.bin, see the notes in `panel_input.md`):
//!
//! - `94 00 lo hi`: raw X axis, 10-bit (`lo` = bits 0..6, `hi` = bits 6..9; the firmware masks
//!   `lo` with 0x3F and `hi` with 0x0F).
//! - `94 01 lo hi`: raw Y axis, same encoding. A non-zero value means the pen is down.
//! - `94 01 00 00`: pen released.
//!
//! The panel reports one axis per packet while the pen is down: an X packet then a Y packet,
//! every [`TOUCH_PERIOD_CYCLES`]. The firmware turns raw values into LCD pixels with a linear
//! calibration; [`raw_for_pixel`] inverts the calibration measured on the XT OS 2.02 firmware.
//!
//! Reply policy: the first complete host packet of any kind, and every later host packet with
//! status `0xFC` (a "request status" command), makes the panel resend every analog and status
//! report.

use std::collections::{BTreeMap, VecDeque};

/// Number of analog channels the panel reports (`0..32`).
pub const ANALOG_CHANNELS: usize = 32;
/// Number of status-table entries the panel reports (`0..8`).
pub const STATUS_ENTRIES: usize = 8;
/// Analog channel whose report unblocks the XT system OS at boot.
pub const BOOT_CHANNEL: u8 = 0x0B;

/// Status byte of an analog channel report.
const STATUS_ANALOG: u8 = 0xB5;
/// Status byte of a status table report.
const STATUS_TABLE: u8 = 0xB2;
/// Host status byte that requests a full resend of the reports.
const STATUS_REQUEST: u8 = 0xFC;
/// Analog value of every channel at power-on, except [`BOOT_CHANNEL`].
const ANALOG_RESET: u16 = 0x200;
/// Mask of a 10-bit analog value.
const ANALOG_MASK: u16 = 0x3FF;
/// Host packets kept verbatim for reporting.
const FIRST_PACKETS_CAP: usize = 64;
/// Status byte of a touch-screen report (raw X or Y, see the module docs).
const STATUS_TOUCH: u8 = 0x94;
/// CPU cycles between touch reports while the pen is down: 8 ms at 240 MHz.
pub const TOUCH_PERIOD_CYCLES: u64 = 1_920_000;
/// Measured calibration of the X axis on the XT OS 2.02 firmware: raw X and the firmware's
/// calibrated X, which the LCD column is `319 - value`. Saturates at the screen edge.
const CAL_X: &[(u16, u16)] = &[
    (0, 0), (32, 7), (64, 20), (128, 45), (192, 70), (256, 95), (320, 120), (384, 146), (448, 169),
    (512, 192), (576, 216), (640, 239), (704, 262), (768, 286), (832, 309), (896, 319), (1023, 319),
];
/// Measured calibration of the Y axis: raw Y and the calibrated Y, which the LCD row is
/// `239 - value`. Saturates at the bottom of the screen.
const CAL_Y: &[(u16, u16)] = &[
    (0, 0), (32, 6), (64, 16), (128, 36), (192, 55), (256, 75), (320, 94), (384, 114), (448, 132),
    (512, 152), (576, 171), (640, 191), (704, 210), (768, 230), (832, 239), (896, 239), (1023, 239),
];
/// Host-bound status byte of a switch press. The firmware runs the switch's action on this
/// packet and, for the repeat keys (INC, DEC, the cursor keys), keeps repeating until the release.
pub const STATUS_SWITCH_PRESS: u8 = 0x91;
/// Host-bound status byte of a switch release. It stops the auto-repeat and does nothing else.
pub const STATUS_SWITCH_RELEASE: u8 = 0x90;
/// Host-bound status byte of a value-dial detent. The packet is `95 00 lo hi` with a signed 8-bit
/// step in `hi << 4 | lo`: `01` is one step up, `0F 0F` (0xFF) one step down. Measured on PATCH PLAY:
/// 001 `+1 +2 +3` gives 007, and `+5 -1 -1` gives 004. The byte b1 has no effect.
pub const STATUS_DIAL: u8 = 0x95;
/// CPU cycles between the detents of one turn: 10 ms at 240 MHz.
pub const DIAL_STEP_GAP_CYCLES: u64 = 2_400_000;
/// Host-bound status byte of an edit-knob report. The packet is `C0 k lo hi`: `k` is the knob number
/// on the LCD minus one (0..8), `lo` the 7-bit value (0..127) and `hi` bit 0 is bit 7 of the value.
/// Measured on the PATCH Edit OSC1 Pitch page: knob 1 is Pitch, 2 Fine, 3 Pit LFO Dp, 4 Env Depth,
/// and 5..8 are the ADSR sliders (Attack, Decay, Sustain, Release). Value 0 and 127 move the
/// parameter to its end of range; the value 255 (`hi` = 1) reads as 127.
pub const STATUS_KNOB: u8 = 0xC0;
/// Number of edit knobs the page reports (the numbers 1..8 on the LCD).
pub const KNOB_COUNT: u8 = 8;
/// CPU cycles a tap holds its switch down: 100 ms at 240 MHz. A tap of this length counts once
/// for INC, DEC and the cursor keys, however close the taps are (measured at 100 ms spacing).
pub const SWITCH_TAP_CYCLES: u64 = 24_000_000;
/// CPU cycles between one release of a switch and the next press of the same switch: 50 ms. Taps
/// queued on the same switch run one after another with this gap, so the firmware sees each as a
/// separate press.
pub const SWITCH_GAP_CYCLES: u64 = 12_000_000;
/// Key-matrix position of each switch, by class (see [`Switch`]). A packet's key index is
/// `(b1 << 3) | b2` for the packet `status b1 b2 00`, which is the matrix position.
const KEY_MATRIX: [u8; 26] =
    [0, 1, 2, 24, 25, 26, 16, 17, 18, 8, 9, 10, 32, 33, 34, 44, 45, 46, 51, 52, 53, 54, 59, 60, 61, 62];
/// Largest raw touch value (10 bits).
const RAW_MAX: u16 = 0x3FF;
/// LCD width and height in pixels.
const LCD_W: f64 = 319.0;
const LCD_H: f64 = 239.0;

/// Piecewise-linear interpolation of a calibration table at `raw`.
fn interp(table: &[(u16, u16)], raw: u16) -> f64 {
    let raw = raw.min(RAW_MAX);
    for pair in table.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if raw <= x1 {
            let t = f64::from(raw - x0) / f64::from(x1 - x0);
            return f64::from(y0) + t * f64::from(y1 - y0);
        }
    }
    f64::from(table[table.len() - 1].1)
}

/// The LCD pixel column the firmware reports for raw X `raw`.
#[must_use]
pub fn pixel_x_for_raw(raw: u16) -> f64 {
    (LCD_W - interp(CAL_X, raw)).clamp(0.0, LCD_W)
}

/// The LCD pixel row the firmware reports for raw Y `raw`.
#[must_use]
pub fn pixel_y_for_raw(raw: u16) -> f64 {
    (LCD_H - interp(CAL_Y, raw)).clamp(0.0, LCD_H)
}

/// The raw (X, Y) values that make the firmware report the LCD pixel nearest to `(x, y)`.
/// Coordinates are clamped to the LCD first. The mapping is measured, so the result is within
/// about one pixel of the requested position.
#[must_use]
pub fn raw_for_pixel(x: f64, y: f64) -> (u16, u16) {
    let x = x.clamp(0.0, LCD_W);
    let y = y.clamp(0.0, LCD_H);
    (nearest_raw(pixel_x_for_raw, x), nearest_raw(pixel_y_for_raw, y))
}

/// The raw value whose forward mapping `f` lands nearest `target`. Ties go to the smaller raw.
fn nearest_raw(f: fn(u16) -> f64, target: f64) -> u16 {
    let mut best = (f64::INFINITY, 0u16);
    for raw in 0..=RAW_MAX {
        let err = (f(raw) - target).abs();
        if err < best.0 {
            best = (err, raw);
        }
    }
    best.1
}

/// A front-panel switch. The discriminant is the switch's class in the system OS: its position in
/// the switch-name list (`TRANSFRM` is class 0). Each switch sends its class through the key
/// matrix, see [`Switch::key_index`]. The names are the firmware's own.
///
/// Verified on the XT OS 2.02 firmware (screenshots in the notes): [`Switch::KeyFunc`] toggles the
/// NUMERIC and PALETTE pages, [`Switch::BankUp`] and [`Switch::BankDown`] move the bank by 10,
/// [`Switch::Mode`] opens the MODE menu, [`Switch::Menu`] opens and closes the menu page,
/// [`Switch::Exit`] closes the PATCH List and the menus, [`Switch::Enter`] opens the PATCH List and
/// selects in it, [`Switch::Inc`] and [`Switch::Dec`] step the patch number, the cursor keys move the
/// PATCH List cursor, and the palette's number keys load or shift patches. [`Switch::Shift`] and
/// [`Switch::Preview`] show no visible effect in the screens tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Switch {
    Transform = 0,
    Preview = 1,
    KeyFunc = 2,
    Num1 = 3,
    Num2 = 4,
    Num3 = 5,
    Num4 = 6,
    Num5 = 7,
    Num6 = 8,
    Num7 = 9,
    Num8 = 10,
    Num9 = 11,
    Num10 = 12,
    BankDown = 13,
    BankUp = 14,
    Mode = 15,
    Menu = 16,
    Exit = 17,
    Enter = 18,
    Dec = 19,
    Up = 20,
    Inc = 21,
    Shift = 22,
    Left = 23,
    Down = 24,
    Right = 25,
}

impl Switch {
    /// Every switch, in class order.
    pub const ALL: [Switch; 26] = [
        Switch::Transform,
        Switch::Preview,
        Switch::KeyFunc,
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
        Switch::BankDown,
        Switch::BankUp,
        Switch::Mode,
        Switch::Menu,
        Switch::Exit,
        Switch::Enter,
        Switch::Dec,
        Switch::Up,
        Switch::Inc,
        Switch::Shift,
        Switch::Left,
        Switch::Down,
        Switch::Right,
    ];

    /// The firmware's name for the switch.
    #[must_use]
    pub fn name(self) -> &'static str {
        const NAMES: [&str; 26] = [
            "TRANSFRM", "PREVIEW", "KEY_FUNC", "NUM_1", "NUM_2", "NUM_3", "NUM_4", "NUM_5", "NUM_6", "NUM_7",
            "NUM_8", "NUM_9", "NUM_10", "BANK_DWN", "BANK_UP", "MODE", "MENU", "EXIT", "ENTER", "DEC", "UP", "INC",
            "SHIFT", "LEFT", "DOWN", "RIGHT",
        ];
        NAMES[usize::from(self as u8)]
    }

    /// The key-matrix index the switch's packets carry: `(b1 << 3) | b2`.
    #[must_use]
    pub fn key_index(self) -> u8 {
        KEY_MATRIX[usize::from(self as u8)]
    }

    /// The four bytes the panel sends for this switch going down (`true`) or up (`false`):
    /// `91 b1 b2 00` for a press, `90 b1 b2 00` for a release.
    #[must_use]
    pub fn packet(self, down: bool) -> [u8; 4] {
        let status = if down { STATUS_SWITCH_PRESS } else { STATUS_SWITCH_RELEASE };
        let index = self.key_index();
        [status, index >> 3, index & 7, 0]
    }
}

/// Pen state and the schedule of its reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Touch {
    /// Pen on the screen.
    pub down: bool,
    /// Raw X and Y of the pen (10-bit), while down.
    pub raw_x: u16,
    pub raw_y: u16,
    /// Cycle of the next X/Y report while the pen is down.
    pub next_due: u64,
    /// A release is waiting to be reported.
    pub release_pending: bool,
}

/// Front-panel MCU state and protocol handling.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Panel {
    /// Current 10-bit analog values reported for channels 0..32.
    pub analog: [u16; ANALOG_CHANNELS],
    /// Current 8-bit status entries 0..8.
    pub status: [u8; STATUS_ENTRIES],
    /// Bytes of the host packet being assembled.
    rx_partial: Vec<u8>,
    /// Count of complete host packets.
    pub host_packets: u64,
    /// Complete host packet counts keyed by status byte.
    pub by_status: BTreeMap<u8, u64>,
    /// The first 64 complete host packets.
    pub first_packets: Vec<[u8; 4]>,
    /// Whether the first host packet has been answered.
    announced: bool,
    /// Pen state and report schedule.
    pub touch: Touch,
    /// Switch packets waiting for their cycle, in due order. Not part of a saved state: a snapshot
    /// is taken between inputs. Taps queued back to back empty within a few taps' length of the last input.
    #[serde(skip)]
    switch_queue: VecDeque<(u64, [u8; 4])>,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    /// Power-on state: every analog channel at mid-scale except [`BOOT_CHANNEL`], all status
    /// entries zero.
    #[must_use]
    pub fn new() -> Self {
        let mut analog = [ANALOG_RESET; ANALOG_CHANNELS];
        analog[usize::from(BOOT_CHANNEL)] = 0;
        Self {
            analog,
            status: [0; STATUS_ENTRIES],
            rx_partial: Vec::with_capacity(4),
            host_packets: 0,
            by_status: BTreeMap::new(),
            first_packets: Vec::new(),
            announced: false,
            touch: Touch::default(),
            switch_queue: VecDeque::new(),
        }
    }

    /// Feed bytes the host transmitted; returns the bytes the panel sends back.
    ///
    /// A byte with bit 7 set starts a new packet and discards an incomplete one. Data bytes
    /// with bit 7 clear extend the current packet; outside a packet they are ignored, which
    /// covers the `00 00 00 00` padding the host sends.
    pub fn host_bytes(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut reply = Vec::new();
        for &b in bytes {
            if b & 0x80 != 0 {
                self.rx_partial.clear();
                self.rx_partial.push(b);
            } else if !self.rx_partial.is_empty() {
                self.rx_partial.push(b);
                if self.rx_partial.len() == 4 {
                    let packet = [self.rx_partial[0], self.rx_partial[1], self.rx_partial[2], self.rx_partial[3]];
                    self.rx_partial.clear();
                    self.on_packet(packet, &mut reply);
                }
            }
        }
        reply
    }

    /// Change one analog channel. Returns its `B5` report for the host (empty when `ch` is out
    /// of range). The value is masked to 10 bits.
    pub fn set_analog(&mut self, ch: u8, value: u16) -> Vec<u8> {
        let Some(slot) = self.analog.get_mut(usize::from(ch)) else {
            return Vec::new();
        };
        *slot = value & ANALOG_MASK;
        analog_report(ch, *slot).to_vec()
    }

    /// Set the pen on the LCD at pixel `(x, y)` (`down == true`), or lift it. A pen going down
    /// reports at `now` and then every [`TOUCH_PERIOD_CYCLES`]. Returns nothing: the reports go
    /// out from [`Panel::touch_reports`].
    pub fn set_touch(&mut self, now: u64, x: f64, y: f64, down: bool) {
        if down {
            let (raw_x, raw_y) = raw_for_pixel(x, y);
            if !self.touch.down {
                self.touch.down = true;
                self.touch.next_due = now;
            }
            self.touch.raw_x = raw_x;
            self.touch.raw_y = raw_y;
        } else if self.touch.down {
            self.touch.down = false;
            self.touch.release_pending = true;
        }
    }

    /// The touch reports due at `now`, to be injected into SCIF channel 2. A pen that went down
    /// sends one X and one Y packet per period; a release sends `94 01 00 00` once.
    pub fn touch_reports(&mut self, now: u64) -> Vec<u8> {
        let mut out = Vec::new();
        if self.touch.release_pending {
            self.touch.release_pending = false;
            // A release is a zero reading on both axes, X first. A zero Y alone, however often
            // repeated, leaves the firmware's pen down: the widget shows pressed and never fires.
            out.extend([STATUS_TOUCH, 0x00, 0x00, 0x00]);
            out.extend([STATUS_TOUCH, 0x01, 0x00, 0x00]);
        }
        if self.touch.down && now >= self.touch.next_due {
            let (x, y) = (self.touch.raw_x, self.touch.raw_y);
            out.extend([STATUS_TOUCH, 0x00, (x & 0x3F) as u8, ((x >> 6) & 0x0F) as u8]);
            out.extend([STATUS_TOUCH, 0x01, (y & 0x3F) as u8, ((y >> 6) & 0x0F) as u8]);
            self.touch.next_due = now + TOUCH_PERIOD_CYCLES;
        }
        out
    }

    /// Queue a switch change due at `now`. The packet goes out with the next panel report at or
    /// after `now`. Changes keep their due order, and equal due cycles keep their call order.
    pub fn set_switch(&mut self, now: u64, switch: Switch, down: bool) {
        self.queue(now, switch.packet(down));
    }

    /// Queue a tap: the press, then the release [`SWITCH_TAP_CYCLES`] later. A tap of a switch that
    /// already has packets queued starts after the last of them plus [`SWITCH_GAP_CYCLES`].
    pub fn tap_switch(&mut self, now: u64, switch: Switch) {
        let key = switch.packet(false);
        let last = self
            .switch_queue
            .iter()
            .filter(|(_, p)| (p[0] == STATUS_SWITCH_PRESS || p[0] == STATUS_SWITCH_RELEASE) && p[1..3] == key[1..3])
            .map(|&(due, _)| due)
            .max();
        let press = last.map_or(now, |due| now.max(due + SWITCH_GAP_CYCLES));
        self.set_switch(press, switch, true);
        self.set_switch(press + SWITCH_TAP_CYCLES, switch, false);
    }

    /// Turn the value dial by `steps` detents at `now`: one `95` packet per detent (`+1` or `-1`),
    /// [`DIAL_STEP_GAP_CYCLES`] apart. Zero steps queue nothing.
    pub fn turn_dial(&mut self, now: u64, steps: i8) {
        let step = if steps < 0 { -1 } else { 1 };
        for i in 0..steps.unsigned_abs() {
            self.queue(now + u64::from(i) * DIAL_STEP_GAP_CYCLES, dial_packet(step));
        }
    }

    /// Set edit knob `knob` (0..[`KNOB_COUNT`], the LCD number minus one) to `value` at `now`. A value
    /// above 127 is clamped to 127. A knob at or above [`KNOB_COUNT`] queues nothing.
    pub fn set_knob(&mut self, now: u64, knob: u8, value: u8) {
        if knob < KNOB_COUNT {
            self.queue(now, knob_packet(knob, value.min(127)));
        }
    }

    /// Insert a packet in the switch queue, due at `due`, after the packets already due by then.
    fn queue(&mut self, due: u64, packet: [u8; 4]) {
        let at = self.switch_queue.partition_point(|&(d, _)| d <= due);
        self.switch_queue.insert(at, (due, packet));
    }

    /// The cycle of the next queued switch packet, `None` when the queue is empty.
    #[must_use]
    pub fn next_switch_due(&self) -> Option<u64> {
        self.switch_queue.front().map(|&(due, _)| due)
    }

    /// The switch packets due at `now`, removed from the queue, in due order.
    pub fn switch_reports(&mut self, now: u64) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(&(due, packet)) = self.switch_queue.front() {
            if due > now {
                break;
            }
            self.switch_queue.pop_front();
            out.extend(packet);
        }
        out
    }

    fn on_packet(&mut self, packet: [u8; 4], reply: &mut Vec<u8>) {
        self.host_packets += 1;
        *self.by_status.entry(packet[0]).or_default() += 1;
        if self.first_packets.len() < FIRST_PACKETS_CAP {
            self.first_packets.push(packet);
        }
        // One full report per packet, even when the first packet is itself a status request.
        if !self.announced || packet[0] == STATUS_REQUEST {
            self.announced = true;
            self.full_report(reply);
        }
    }

    fn full_report(&self, out: &mut Vec<u8>) {
        for (ch, &value) in self.analog.iter().enumerate() {
            out.extend(analog_report(ch as u8, value));
        }
        for (idx, &value) in self.status.iter().enumerate() {
            out.extend(status_report(idx as u8, value));
        }
    }
}

/// `95 00 lo hi` for one value-dial step of `step` (`+1` or `-1`, as an 8-bit two's complement
/// value in `hi << 4 | lo`).
#[must_use]
pub fn dial_packet(step: i8) -> [u8; 4] {
    let v = step as u8;
    [STATUS_DIAL, 0, v & 0x0F, v >> 4]
}

/// `C0 knob lo hi` for an edit knob at `value` (7 bits, `hi` = bit 7 of the value).
#[must_use]
pub fn knob_packet(knob: u8, value: u8) -> [u8; 4] {
    [STATUS_KNOB, knob, value & 0x7F, (value >> 7) & 1]
}

/// `B5 ch lo hi` for a 10-bit analog value.
fn analog_report(ch: u8, value: u16) -> [u8; 4] {
    [STATUS_ANALOG, ch, (value & 0x3F) as u8, ((value >> 6) & 0x0F) as u8]
}

/// `B2 idx lo hi` for an 8-bit status value.
fn status_report(idx: u8, value: u8) -> [u8; 4] {
    [STATUS_TABLE, idx, value & 0x0F, value >> 4]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Status-request packet from the host (`fc 02 00 00`).
    const REQUEST: [u8; 4] = [0xFC, 0x02, 0x00, 0x00];
    /// Full report size: one `B5` per analog channel plus one `B2` per status entry.
    const FULL_LEN: usize = 4 * (ANALOG_CHANNELS + STATUS_ENTRIES);

    /// Decode a reply into (channel -> analog value, index -> status value), checking framing.
    fn decode(reply: &[u8]) -> (BTreeMap<u8, u16>, BTreeMap<u8, u8>) {
        let mut analog = BTreeMap::new();
        let mut status = BTreeMap::new();
        for p in reply.chunks_exact(4) {
            assert!(p[0] & 0x80 != 0, "packet must start with a status byte");
            assert!(p[1..].iter().all(|b| b & 0x80 == 0), "data bytes must have bit 7 clear");
            match p[0] {
                0xB5 => {
                    let value = (u16::from(p[3] & 0x0F) << 6) | u16::from(p[2] & 0x3F);
                    assert!(analog.insert(p[1], value).is_none());
                }
                0xB2 => {
                    let value = (p[2] & 0x0F) | (p[3] << 4);
                    assert!(status.insert(p[1], value).is_none());
                }
                other => panic!("unexpected reply status {other:#04x}"),
            }
        }
        (analog, status)
    }

    #[test]
    fn power_on_state() {
        let p = Panel::new();
        assert_eq!(p.analog[usize::from(BOOT_CHANNEL)], 0);
        assert!(p.analog.iter().enumerate().all(|(ch, &v)| ch == 0x0B || v == 0x200));
        assert_eq!(p.status, [0; STATUS_ENTRIES]);
        assert_eq!(p.host_packets, 0);
    }

    #[test]
    fn idle_padding_is_ignored() {
        let mut p = Panel::new();
        assert!(p.host_bytes(&[0, 0, 0, 0, 0, 0, 0, 0]).is_empty());
        assert_eq!(p.host_packets, 0);
    }

    #[test]
    fn packet_split_across_calls_is_assembled() {
        let mut p = Panel::new();
        p.host_bytes(&[0xF1, 0x07]);
        assert_eq!(p.host_packets, 0);
        p.host_bytes(&[0x00]);
        assert_eq!(p.host_packets, 0);
        p.host_bytes(&[0x00]);
        assert_eq!(p.host_packets, 1);
        assert_eq!(p.first_packets, vec![[0xF1, 0x07, 0x00, 0x00]]);
        assert_eq!(p.by_status.get(&0xF1), Some(&1));
    }

    #[test]
    fn status_byte_discards_incomplete_packet() {
        let mut p = Panel::new();
        p.host_bytes(&[0xF1, 0x07, 0x00, 0xF0, 0x01, 0x01, 0x00]);
        assert_eq!(p.host_packets, 1);
        assert_eq!(p.first_packets, vec![[0xF0, 0x01, 0x01, 0x00]]);
        assert_eq!(p.by_status.get(&0xF1), None);
    }

    #[test]
    fn data_outside_a_packet_is_ignored() {
        let mut p = Panel::new();
        p.host_bytes(&[0x05, 0x06, 0xF1, 0x07, 0x00, 0x00, 0x01, 0x02]);
        assert_eq!(p.host_packets, 1);
        assert_eq!(p.first_packets, vec![[0xF1, 0x07, 0x00, 0x00]]);
    }

    #[test]
    fn first_packet_gets_full_report_then_only_requests_do() {
        let mut p = Panel::new();
        let first = p.host_bytes(&[0xF1, 0x07, 0x00, 0x00]);
        assert_eq!(first.len(), FULL_LEN);
        assert!(p.host_bytes(&[0xF0, 0x01, 0x01, 0x00]).is_empty());
        assert!(p.host_bytes(&[0xF4, 0x10, 0x20, 0x00]).is_empty());
        assert_eq!(p.host_bytes(&REQUEST).len(), FULL_LEN);
        assert_eq!(p.host_packets, 4);
    }

    #[test]
    fn first_packet_being_a_request_gets_one_full_report() {
        let mut p = Panel::new();
        assert_eq!(p.host_bytes(&REQUEST).len(), FULL_LEN);
        assert_eq!(p.host_bytes(&REQUEST).len(), FULL_LEN);
    }

    #[test]
    fn full_report_decodes_to_the_firmware_values() {
        let mut p = Panel::new();
        p.status[3] = 0xA7;
        p.status[7] = 0xFF;
        p.set_analog(5, 0x3FF);
        let reply = p.host_bytes(&REQUEST);
        let (analog, status) = decode(&reply);
        assert_eq!(analog.len(), ANALOG_CHANNELS);
        assert_eq!(status.len(), STATUS_ENTRIES);
        assert_eq!(analog[&BOOT_CHANNEL], 0);
        assert_eq!(analog[&0], 0x200);
        assert_eq!(analog[&5], 0x3FF);
        assert_eq!(status[&3], 0xA7);
        assert_eq!(status[&7], 0xFF);
        assert_eq!(status[&0], 0);
    }

    #[test]
    fn analog_split_uses_six_low_bits_and_four_high_bits() {
        // 0x2C5 = 0b10_1100_0101: lo = 0b00_0101 (0x05), hi = 0b1011 (0x0B).
        assert_eq!(analog_report(9, 0x2C5), [0xB5, 9, 0x05, 0x0B]);
        // The highest value uses both fields fully.
        assert_eq!(analog_report(0, 0x3FF), [0xB5, 0, 0x3F, 0x0F]);
    }

    #[test]
    fn status_split_uses_two_nibbles() {
        assert_eq!(status_report(2, 0xA7), [0xB2, 2, 0x07, 0x0A]);
        assert_eq!(status_report(2, 0x00), [0xB2, 2, 0x00, 0x00]);
    }

    #[test]
    fn set_analog_reports_one_channel_and_masks_value() {
        let mut p = Panel::new();
        let report = p.set_analog(12, 0xFFFF);
        assert_eq!(report, vec![0xB5, 12, 0x3F, 0x0F]);
        assert_eq!(p.analog[12], 0x3FF);
        assert!(p.set_analog(32, 1).is_empty());
        assert_eq!(p.analog.len(), ANALOG_CHANNELS);
    }

    #[test]
    fn first_packets_are_capped_but_counted() {
        let mut p = Panel::new();
        for _ in 0..70 {
            p.host_bytes(&[0xF3, 0x37, 0x03, 0x5A]);
        }
        assert_eq!(p.host_packets, 70);
        assert_eq!(p.first_packets.len(), FIRST_PACKETS_CAP);
        assert_eq!(p.by_status.get(&0xF3), Some(&70));
    }

    #[test]
    fn touch_mapping_matches_the_measured_calibration() {
        // Measured on the firmware: raw 723 / 52 lands on the OSC1 tab (x 50, y 226).
        assert!((pixel_x_for_raw(723) - 50.0).abs() < 2.0);
        assert!((pixel_y_for_raw(52) - 226.0).abs() < 2.0);
        // Raw 128 / 896 is the top of the screen near the MENU button, as in the sweep.
        assert!((pixel_x_for_raw(128) - 274.0).abs() < 1.0);
        assert!(pixel_y_for_raw(896) < 1.0);
    }

    #[test]
    fn raw_for_pixel_inverts_the_forward_mapping() {
        for &(x, y) in &[(0.0, 0.0), (50.0, 226.0), (160.0, 120.0), (300.0, 8.0), (319.0, 239.0)] {
            let (rx, ry) = raw_for_pixel(x, y);
            assert!((pixel_x_for_raw(rx) - x).abs() <= 2.0, "x {x} -> raw {rx}");
            assert!((pixel_y_for_raw(ry) - y).abs() <= 2.0, "y {y} -> raw {ry}");
        }
        // Off-screen coordinates clamp to the edge.
        assert_eq!(raw_for_pixel(-5.0, 240.0), raw_for_pixel(0.0, 239.0));
    }

    #[test]
    fn touch_down_streams_x_then_y_and_release_sends_zero() {
        let mut p = Panel::new();
        p.set_touch(1000, 50.0, 226.0, true);
        let (rx, ry) = raw_for_pixel(50.0, 226.0);
        let first = p.touch_reports(1000);
        let x = [0x94, 0x00, (rx & 0x3F) as u8, ((rx >> 6) & 0x0F) as u8];
        let y = [0x94, 0x01, (ry & 0x3F) as u8, ((ry >> 6) & 0x0F) as u8];
        assert_eq!(first, [x, y].concat());
        // Nothing again until one period has passed.
        assert!(p.touch_reports(1000 + TOUCH_PERIOD_CYCLES - 1).is_empty());
        assert_eq!(p.touch_reports(1000 + TOUCH_PERIOD_CYCLES).len(), 8);
        p.set_touch(0, 50.0, 226.0, false);
        assert_eq!(p.touch_reports(1234), vec![0x94, 0x00, 0x00, 0x00, 0x94, 0x01, 0x00, 0x00]);
        assert!(p.touch_reports(1235).is_empty());
    }

    #[test]
    fn switch_classes_are_their_list_positions() {
        for (i, sw) in Switch::ALL.iter().enumerate() {
            assert_eq!(usize::from(*sw as u8), i);
        }
        assert_eq!(Switch::Inc.name(), "INC");
        assert_eq!(Switch::BankUp.name(), "BANK_UP");
        assert_eq!(Switch::Num10.name(), "NUM_10");
    }

    #[test]
    fn switch_packets_follow_the_key_matrix() {
        // The key table at sys202 0x880EA5B8 maps matrix index to class; these are the indices of
        // the classes above, as the firmware reads them.
        assert_eq!(Switch::KeyFunc.packet(true), [0x91, 0, 2, 0]);
        assert_eq!(Switch::KeyFunc.packet(false), [0x90, 0, 2, 0]);
        assert_eq!(Switch::BankUp.packet(true), [0x91, 4, 2, 0]);
        assert_eq!(Switch::Mode.packet(true), [0x91, 5, 4, 0]);
        assert_eq!(Switch::Exit.packet(true), [0x91, 5, 6, 0]);
        assert_eq!(Switch::Enter.packet(true), [0x91, 6, 3, 0]);
        assert_eq!(Switch::Inc.packet(true), [0x91, 6, 6, 0]);
        assert_eq!(Switch::Right.packet(true), [0x91, 7, 6, 0]);
        for sw in Switch::ALL {
            let p = sw.packet(true);
            assert!(p[0] & 0x80 != 0 && p[1..].iter().all(|b| b & 0x80 == 0), "{sw:?} framing");
            assert!(p[1] < 8 && p[2] < 8, "{sw:?} index outside the 8 x 8 matrix");
        }
        // Each switch has its own matrix position.
        let mut indices: Vec<u8> = Switch::ALL.iter().map(|sw| sw.key_index()).collect();
        indices.sort_unstable();
        indices.dedup();
        assert_eq!(indices.len(), Switch::ALL.len());
    }

    #[test]
    fn tap_presses_then_releases_after_one_hundred_milliseconds() {
        let mut p = Panel::new();
        p.tap_switch(1000, Switch::Inc);
        assert_eq!(p.next_switch_due(), Some(1000));
        assert!(p.switch_reports(999).is_empty());
        assert_eq!(p.switch_reports(1000), Switch::Inc.packet(true).to_vec());
        assert!(p.switch_reports(1000 + SWITCH_TAP_CYCLES - 1).is_empty());
        assert_eq!(p.switch_reports(1000 + SWITCH_TAP_CYCLES), Switch::Inc.packet(false).to_vec());
        assert_eq!(p.next_switch_due(), None);
        assert_eq!(SWITCH_TAP_CYCLES, 24_000_000);
    }

    #[test]
    fn taps_of_one_switch_run_one_after_another() {
        // Two taps queued at the same instant: the second starts a gap after the first release.
        let mut p = Panel::new();
        p.tap_switch(0, Switch::Inc);
        p.tap_switch(0, Switch::Inc);
        let out = p.switch_reports(u64::MAX);
        let statuses: Vec<u8> = out.chunks_exact(4).map(|c| c[0]).collect();
        assert_eq!(statuses, vec![0x91, 0x90, 0x91, 0x90]);
        assert!(p.switch_reports(u64::MAX).is_empty());
        // The second press is due after the first release plus the gap.
        let mut q = Panel::new();
        q.tap_switch(0, Switch::Inc);
        q.tap_switch(0, Switch::Inc);
        assert_eq!(q.next_switch_due(), Some(0));
        // Only the first press and release (8 bytes) are due before the second press at 36 ms.
        assert_eq!(q.switch_reports(SWITCH_TAP_CYCLES + SWITCH_GAP_CYCLES - 1).len(), 8);
        assert_eq!(q.next_switch_due(), Some(SWITCH_TAP_CYCLES + SWITCH_GAP_CYCLES));
    }

    #[test]
    fn taps_of_different_switches_do_not_wait_for_each_other() {
        let mut p = Panel::new();
        p.tap_switch(0, Switch::Inc);
        p.tap_switch(0, Switch::Dec);
        let out = p.switch_reports(0);
        assert_eq!(out, [Switch::Inc.packet(true), Switch::Dec.packet(true)].concat());
    }

    #[test]
    fn dial_packets_match_the_measured_encoding() {
        // Measured on PATCH PLAY: `95 00 01 00` is +1 and `95 00 0F 0F` (0xFF) is -1.
        assert_eq!(dial_packet(1), [0x95, 0x00, 0x01, 0x00]);
        assert_eq!(dial_packet(3), [0x95, 0x00, 0x03, 0x00]);
        assert_eq!(dial_packet(8), [0x95, 0x00, 0x08, 0x00]);
        assert_eq!(dial_packet(-1), [0x95, 0x00, 0x0F, 0x0F]);
        assert_eq!(dial_packet(-2), [0x95, 0x00, 0x0E, 0x0F]);
        for step in i8::MIN..=i8::MAX {
            let p = dial_packet(step);
            assert!(p[0] & 0x80 != 0 && p[1..].iter().all(|b| b & 0x80 == 0), "{step} framing");
        }
    }

    #[test]
    fn turn_dial_queues_one_packet_per_detent_spaced_apart() {
        let mut p = Panel::new();
        p.turn_dial(1000, 3);
        assert_eq!(p.next_switch_due(), Some(1000));
        assert_eq!(p.switch_reports(1000), dial_packet(1).to_vec());
        assert!(p.switch_reports(1000 + DIAL_STEP_GAP_CYCLES - 1).is_empty());
        let rest = p.switch_reports(u64::MAX);
        assert_eq!(rest, [dial_packet(1), dial_packet(1)].concat());
        assert_eq!(p.next_switch_due(), None);
    }

    #[test]
    fn turn_dial_turns_down_with_negative_steps_and_ignores_zero() {
        let mut p = Panel::new();
        p.turn_dial(0, 0);
        assert_eq!(p.next_switch_due(), None);
        p.turn_dial(0, -2);
        assert_eq!(p.switch_reports(u64::MAX), [dial_packet(-1), dial_packet(-1)].concat());
    }

    #[test]
    fn knob_packets_match_the_measured_encoding() {
        // Measured on the OSC1 Pitch page: knob 0 (LCD 1) is `C0 00 lo hi`, value 127 is `7F 00`.
        assert_eq!(knob_packet(0, 0), [0xC0, 0x00, 0x00, 0x00]);
        assert_eq!(knob_packet(0, 127), [0xC0, 0x00, 0x7F, 0x00]);
        assert_eq!(knob_packet(4, 127), [0xC0, 0x04, 0x7F, 0x00]);
        assert_eq!(knob_packet(7, 0x80), [0xC0, 0x07, 0x00, 0x01]);
        for knob in 0..KNOB_COUNT {
            for value in 0..=u8::MAX {
                let p = knob_packet(knob, value);
                assert!(p[0] & 0x80 != 0 && p[1..].iter().all(|b| b & 0x80 == 0), "knob {knob} value {value}");
            }
        }
    }

    #[test]
    fn set_knob_queues_one_packet_and_rejects_unknown_knobs() {
        let mut p = Panel::new();
        p.set_knob(500, 2, 64);
        assert_eq!(p.next_switch_due(), Some(500));
        assert_eq!(p.switch_reports(500), knob_packet(2, 64).to_vec());
        p.set_knob(600, 2, 200);
        assert_eq!(p.switch_reports(600), knob_packet(2, 127).to_vec());
        p.set_knob(700, KNOB_COUNT, 1);
        assert_eq!(p.next_switch_due(), None);
    }

    #[test]
    fn dial_packets_do_not_delay_a_tap() {
        // A dial turn queued just before a tap must not push the tap's press back by the key gap.
        let mut p = Panel::new();
        p.turn_dial(0, 2);
        p.tap_switch(0, Switch::Inc);
        let out = p.switch_reports(0);
        assert_eq!(out, [dial_packet(1), Switch::Inc.packet(true)].concat());
    }

    #[test]
    fn touch_reports_decode_through_the_firmware_packet_rules() {
        // Every touch byte has bit 7 clear except the status byte, so the host parser frames it.
        let mut p = Panel::new();
        p.set_touch(0, 160.0, 120.0, true);
        let reports = p.touch_reports(0);
        for packet in reports.chunks_exact(4) {
            assert!(packet[0] & 0x80 != 0);
            assert!(packet[1..].iter().all(|b| b & 0x80 == 0));
        }
    }
}

