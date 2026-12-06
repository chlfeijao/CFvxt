//! Reading a `.syx` file: its `SysEx` messages, and which machine they are for.
//!
//! The file is only split and labelled here. The engine queues the messages and the running firmware
//! decides what it accepts.

use std::fmt;

use crate::engine::CardMode;

/// The largest `.syx` file that is read, in bytes.
pub const MAX_FILE_BYTES: usize = 4 << 20;

/// Why a `.syx` file cannot be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyxError {
    /// The file holds no `SysEx` messages.
    Empty,
    /// The file is larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// The file ends inside a `SysEx` message, or a message is cut by a status byte.
    Truncated,
    /// A byte outside a message is neither `SysEx` nor real-time.
    NotSysex,
}

impl fmt::Display for SyxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "The file holds no SysEx messages.",
            Self::TooLarge => "The file is larger than 4 MB.",
            Self::Truncated => "The file ends inside a SysEx message.",
            Self::NotSysex => "This is not a SysEx (.syx) file.",
        })
    }
}

impl std::error::Error for SyxError {}

/// MIDI real-time bytes (`F8..=FF`), which may appear anywhere. `F7` ends a `SysEx` message and is not one.
const fn is_realtime(b: u8) -> bool {
    b >= 0xF8
}

/// Split a `.syx` file into its messages. Each `F0 … F7` message is returned whole, with its framing
/// bytes. Real-time bytes between messages are skipped.
///
/// # Errors
/// [`SyxError::TooLarge`] past [`MAX_FILE_BYTES`], [`SyxError::NotSysex`] for a byte outside a message
/// that is not real-time, [`SyxError::Truncated`] for a message with no `F7` before the file ends or
/// before a status byte, and [`SyxError::Empty`] when there is no message at all.
pub fn split(bytes: &[u8]) -> Result<Vec<Vec<u8>>, SyxError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(SyxError::TooLarge);
    }
    let mut messages = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == 0xF0 {
            let start = i;
            i += 1;
            loop {
                match bytes.get(i) {
                    None => return Err(SyxError::Truncated),
                    Some(0xF7) => {
                        messages.push(bytes[start..=i].to_vec());
                        i += 1;
                        break;
                    }
                    Some(&x) if x >= 0x80 && !is_realtime(x) => return Err(SyxError::Truncated),
                    Some(_) => i += 1,
                }
            }
        } else if is_realtime(b) {
            i += 1;
        } else {
            return Err(SyxError::NotSysex);
        }
    }
    if messages.is_empty() { Err(SyxError::Empty) } else { Ok(messages) }
}

/// The machine a `.syx` file is for, read from its first Roland message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Roland D-50 data (the VC-1 card).
    D50,
    /// V-Synth data (model `00 53`).
    VSynth,
    /// VC-2 data (model `00 00 0D`).
    Vc2,
    /// No Roland message, or a model this engine does not know.
    Unknown,
}

/// The target of a split file: from the first message that starts `F0 41` (Roland), by its model bytes.
#[must_use]
pub fn target(messages: &[Vec<u8>]) -> Target {
    let Some(msg) = messages.iter().find(|m| m.starts_with(&[0xF0, 0x41])) else {
        return Target::Unknown;
    };
    match msg.get(3..) {
        Some([0x14, ..]) => Target::D50,
        Some([0x00, 0x53, ..]) => Target::VSynth,
        Some([0x00, 0x00, 0x0D, ..]) => Target::Vc2,
        _ => Target::Unknown,
    }
}

impl Target {
    /// The V-CARD setting that runs this target, or `None` when it runs on no card setting.
    #[must_use]
    pub fn card(self) -> Option<CardMode> {
        match self {
            Self::D50 => Some(CardMode::Vc1),
            Self::VSynth => Some(CardMode::VSynth),
            Self::Vc2 => Some(CardMode::Vc2),
            Self::Unknown => None,
        }
    }

    /// The name of the machine, for messages to the user.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::D50 => "D-50",
            Self::VSynth => "V-Synth",
            Self::Vc2 => "VC-2",
            Self::Unknown => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test message: `F0`, the given bytes, `F7`. Not Roland data.
    fn msg(body: &[u8]) -> Vec<u8> {
        let mut m = vec![0xF0];
        m.extend_from_slice(body);
        m.push(0xF7);
        m
    }

    #[test]
    fn split_returns_each_message_and_skips_realtime_between_them() {
        let a = msg(&[0x41, 0x01, 0x02]);
        let b = msg(&[0x43, 0x05]);
        let mut file = a.clone();
        file.push(0xF8);
        file.extend_from_slice(&b);
        assert_eq!(split(&file), Ok(vec![a, b]));
    }

    #[test]
    fn split_rejects_a_message_cut_by_a_new_start() {
        assert_eq!(split(&[0xF0, 0x41, 0xF0, 0x42, 0xF7]), Err(SyxError::Truncated));
    }

    #[test]
    fn split_rejects_a_message_without_its_end() {
        assert_eq!(split(&[0xF0, 0x41, 0x02]), Err(SyxError::Truncated));
    }

    #[test]
    fn split_rejects_channel_data_outside_a_message() {
        assert_eq!(split(&[0x90, 0x3C, 0x40]), Err(SyxError::NotSysex));
    }

    #[test]
    fn split_rejects_a_file_with_no_message() {
        assert_eq!(split(&[]), Err(SyxError::Empty));
        assert_eq!(split(&[0xF8, 0xFE]), Err(SyxError::Empty));
    }

    #[test]
    fn split_rejects_a_file_over_the_size_limit_first() {
        let big = vec![0x00; MAX_FILE_BYTES + 1];
        assert_eq!(split(&big), Err(SyxError::TooLarge));
    }

    #[test]
    fn target_reads_the_model_of_the_first_roland_message() {
        let d50 = msg(&[0x41, 0x00, 0x14, 0x12, 0x00]);
        let vs = msg(&[0x41, 0x10, 0x00, 0x53, 0x12, 0x10]);
        let vc2 = msg(&[0x41, 0x10, 0x00, 0x00, 0x0D, 0x12]);
        assert_eq!(target(std::slice::from_ref(&d50)), Target::D50);
        assert_eq!(target(&[vs]), Target::VSynth);
        assert_eq!(target(&[vc2]), Target::Vc2);
        let other_first = msg(&[0x7E, 0x00, 0x06]);
        assert_eq!(target(&[other_first, d50]), Target::D50);
    }

    #[test]
    fn target_is_unknown_without_a_known_roland_model() {
        assert_eq!(target(&[msg(&[0x43, 0x10, 0x00])]), Target::Unknown);
        assert_eq!(target(&[msg(&[0x7E, 0x00])]), Target::Unknown);
    }

    #[test]
    fn target_maps_to_a_card_setting_and_a_label() {
        assert_eq!(Target::D50.card(), Some(CardMode::Vc1));
        assert_eq!(Target::VSynth.card(), Some(CardMode::VSynth));
        assert_eq!(Target::Vc2.card(), Some(CardMode::Vc2));
        assert_eq!(Target::Unknown.card(), None);
        assert_eq!(Target::D50.label(), "D-50");
    }
}
