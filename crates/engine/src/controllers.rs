//! The performance controllers the XT rack lacks (C1/C2 knobs, Time Trip pad X/Y, D Beam), driven
//! from the host as MIDI Control Changes.
//!
//! The V-Synth OS keeps, in its System controller block, the CC number each panel controller sends.
//! The same assignment works on receive: a CC with an assigned number, on the channel Part 1 receives
//! on, moves the matching matrix source (KNOB1, PAD-X, BEAM-L and so on) as the controller itself would.
//! The plugin writes its own five numbers into those slots ([`setup_messages`]) and then sends
//! [`cc`] on [`CHANNEL`].
//!
//! System controller block: `DT1` address `02 00 40 xx`, `xx = pid - 0x7F`. A slot's value is the CC
//! number itself (`0` = off; `32` is not offered). Slots and the matrix sources they move:
//!
//! | pid    | slot                  | moves             |
//! |--------|-----------------------|-------------------|
//! | `0x87`..=`0x8C` | D Beam 1–3 L/R | nothing on the XT |
//! | `0x8D` | D Beam 4 L            | BEAM-L            |
//! | `0x8E` | D Beam 4 R            | BEAM-R            |
//! | `0x8F` | Pad X assign (XY)     | PAD-X, +PAD-X     |
//! | `0x90` | Pad Y assign (XY)     | PAD-Y, +PAD-Y     |
//! | `0x91` | Pad X assign (TT)     | no matrix source  |
//! | `0x92` | Pad Y assign (TT)     | no matrix source  |
//! | `0x93` | Knob 1 assign         | KNOB1             |
//! | `0x94` | Knob 2 assign         | KNOB2             |
//!
//! The pad slots act the same in either pad mode. TRIP-R follows no CC.

use crate::synth_state::dt1_u7;

/// A host-driven performance controller, in the index order used everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Controller {
    C1,
    C2,
    PadX,
    PadY,
    Beam,
}

impl Controller {
    /// Every controller, in index order.
    pub const ALL: [Controller; 5] = [Controller::C1, Controller::C2, Controller::PadX, Controller::PadY, Controller::Beam];
}

/// The CC number the plugin sends for `c`. No factory patch uses these as a matrix CC source, and
/// none is an XT default assignment (the default E1–E8 external CCs are 16–19 and 48–51, the pad
/// 80–83, the knobs 2 and 34, the pedals 7 and 11).
#[must_use]
pub const fn cc(c: Controller) -> u8 {
    match c {
        Controller::C1 => 20,
        Controller::C2 => 21,
        Controller::PadX => 22,
        Controller::PadY => 23,
        Controller::Beam => 24,
    }
}

/// The 0-based MIDI channel the controller CCs go on: the channel Part 1 (the patch, all its zones)
/// receives on by default. CCs on other channels move nothing.
pub const CHANNEL: u8 = 0;

/// Parameter id of the Time Trip pad Hold switch. It sits in the patch's arpeggio/controller block
/// (read at the arpeggio block's base), not in patch common.
pub const PAD_HOLD_PID: usize = 0x042D;

/// How long the V-Synth OS must stay active, in machine cycles, before the worker queues the
/// controller setup. In a cold boot the OS tables read as valid about 10 s in, but the OS takes
/// MIDI only about 31 s after that, and a setup sent earlier is lost. 40 s leaves a margin.
pub const CONTROLLER_SETTLE_CYCLES: u64 = machine::dsp::CPU_HZ * 40;

/// First parameter id of the System controller block (offset 0 of its `DT1` address).
const SYSTEM_CONTROLLER_FIRST_PID: usize = 0x7F;

/// `DT1` address of System controller parameter `pid` (`02 00 40 xx`).
#[must_use]
pub const fn addr_system_controller(pid: usize) -> [u8; 4] {
    [0x02, 0x00, 0x40, (pid - SYSTEM_CONTROLLER_FIRST_PID) as u8]
}

/// The System controller slots that carry `c`'s CC number. Beam fills both sides of the one D Beam
/// slot the XT reads, so the single Beam value moves BEAM-L and BEAM-R together.
#[must_use]
pub const fn slots(c: Controller) -> &'static [usize] {
    match c {
        Controller::C1 => &[0x93],
        Controller::C2 => &[0x94],
        Controller::PadX => &[0x8F],
        Controller::PadY => &[0x90],
        Controller::Beam => &[0x8D, 0x8E],
    }
}

/// The `DT1` messages that assign each controller's slots its CC number. They change System
/// settings in RAM only (lost on reboot, kept until then), so they are sent after every boot,
/// snapshot load or state restore. Send them paced, not as one burst: a burst overruns MIDI IN.
#[must_use]
pub fn setup_messages() -> Vec<Vec<u8>> {
    Controller::ALL
        .iter()
        .flat_map(|&c| slots(c).iter().map(move |&pid| dt1_u7(addr_system_controller(pid), cc(c))))
        .collect()
}

/// Parameter id of the System clock source: `0` = the XT's own clock, `1` = MIDI clock. With MIDI
/// clock the arpeggio, tempo-synced LFOs, delays and oscillators run at the tempo the incoming `F8`
/// ticks give, and the arpeggio stops when no ticks arrive. It is a System common parameter: `DT1`
/// address `02 00 00 xx`, `xx = pid - 0x39`.
pub const CLOCK_SOURCE_PID: usize = 0x41;

/// First parameter id of the System common block (offset 0 of its `DT1` address).
const SYSTEM_COMMON_FIRST_PID: usize = 0x39;

/// `DT1` address of System common parameter `pid` (`02 00 00 xx`).
#[must_use]
pub const fn addr_system_common(pid: usize) -> [u8; 4] {
    [0x02, 0x00, 0x00, (pid - SYSTEM_COMMON_FIRST_PID) as u8]
}

/// The `DT1` that sets the clock source: MIDI clock when `external`, else the XT's own. RAM only,
/// like [`setup_messages`], so it is sent after every boot, snapshot load or state restore.
#[must_use]
pub fn clock_source_message(external: bool) -> Vec<u8> {
    dt1_u7(addr_system_common(CLOCK_SOURCE_PID), u8::from(external))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn setup_messages_assign_each_slot_its_cc() {
        let recorded: [([u8; 4], Controller); 6] = [
            ([0x02, 0x00, 0x40, 0x14], Controller::C1),
            ([0x02, 0x00, 0x40, 0x15], Controller::C2),
            ([0x02, 0x00, 0x40, 0x10], Controller::PadX),
            ([0x02, 0x00, 0x40, 0x11], Controller::PadY),
            ([0x02, 0x00, 0x40, 0x0E], Controller::Beam),
            ([0x02, 0x00, 0x40, 0x0F], Controller::Beam),
        ];
        let messages = setup_messages();
        assert_eq!(messages.len(), recorded.len());
        for (addr, c) in recorded {
            assert!(messages.contains(&dt1_u7(addr, cc(c))), "no message assigns {c:?} at {addr:02X?}");
        }
        let values: BTreeSet<u8> = messages.iter().map(|m| m[10]).collect();
        let expected: BTreeSet<u8> = Controller::ALL.iter().map(|&c| cc(c)).collect();
        assert_eq!(values, expected);
    }

    #[test]
    fn the_clock_source_message_writes_system_common_offset_8() {
        assert_eq!(addr_system_common(CLOCK_SOURCE_PID), [0x02, 0x00, 0x00, 0x08]);
        let on = clock_source_message(true);
        let off = clock_source_message(false);
        assert_eq!(&on[6..11], &[0x02, 0x00, 0x00, 0x08, 0x01]);
        assert_eq!(&off[6..11], &[0x02, 0x00, 0x00, 0x08, 0x00]);
        assert!(!setup_messages().contains(&on), "the clock source is not part of the controller setup");
    }

    #[test]
    fn cc_numbers_are_distinct_valid_and_not_bank_lsb() {
        let numbers: BTreeSet<u8> = Controller::ALL.iter().map(|&c| cc(c)).collect();
        assert_eq!(numbers.len(), Controller::ALL.len());
        assert!(numbers.iter().all(|&n| (1..=95).contains(&n) && n != 32));
        const { assert!(CHANNEL < 16) };
    }
}
