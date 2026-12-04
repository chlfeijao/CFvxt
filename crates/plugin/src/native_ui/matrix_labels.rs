//! Short and long labels for the matrix sources and destinations shown on the HD MATRIX page.
//!
//! A source value is the CC number for `1..=95` (32 is a hole the firmware shows as `OFF`) and the
//! named sources above that. A destination value indexes the measured destination list.

use vxt_engine::controllers::Controller;

use Group::{Amp, BendAft, Cc, Controllers, Cosm1, Cosm2, Fx, Off, Osc1, Osc2, VeloKey};

/// Section a matrix label belongs to, in the order the page lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Off,
    Cc,
    BendAft,
    VeloKey,
    Controllers,
    Osc1,
    Osc2,
    Cosm1,
    Cosm2,
    Amp,
    Fx,
}

/// One matrix entry: firmware-style `short` text, plain-caps `words`, and its `group`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Label {
    pub short: &'static str,
    pub words: &'static str,
    pub group: Group,
}

/// One table entry: firmware-style short text, plain-caps words, and its group.
const fn l(short: &'static str, words: &'static str, group: Group) -> Label {
    Label {
        short,
        words,
        group,
    }
}

/// Source labels, indexed by source value `0..=108`.
pub(crate) const SOURCES: [Label; 109] = [
    l("OFF", "", Off),
    l("CC01", "MOD WHEEL", Cc),
    l("CC02", "BREATH", Cc),
    l("CC03", "CONTROL 3", Cc),
    l("CC04", "FOOT", Cc),
    l("CC05", "CONTROL 5", Cc),
    l("CC06", "CONTROL 6", Cc),
    l("CC07", "VOLUME", Cc),
    l("CC08", "CONTROL 8", Cc),
    l("CC09", "CONTROL 9", Cc),
    l("CC10", "PAN", Cc),
    l("CC11", "EXPRESSION", Cc),
    l("CC12", "CONTROL 12", Cc),
    l("CC13", "CONTROL 13", Cc),
    l("CC14", "CONTROL 14", Cc),
    l("CC15", "CONTROL 15", Cc),
    l("CC16", "CONTROL 16", Cc),
    l("CC17", "CONTROL 17", Cc),
    l("CC18", "CONTROL 18", Cc),
    l("CC19", "CONTROL 19", Cc),
    l("CC20", "CONTROL 20", Cc),
    l("CC21", "CONTROL 21", Cc),
    l("CC22", "CONTROL 22", Cc),
    l("CC23", "CONTROL 23", Cc),
    l("CC24", "CONTROL 24", Cc),
    l("CC25", "CONTROL 25", Cc),
    l("CC26", "CONTROL 26", Cc),
    l("CC27", "CONTROL 27", Cc),
    l("CC28", "CONTROL 28", Cc),
    l("CC29", "CONTROL 29", Cc),
    l("CC30", "CONTROL 30", Cc),
    l("CC31", "CONTROL 31", Cc),
    l("OFF", "", Off),
    l("CC33", "CONTROL 33", Cc),
    l("CC34", "CONTROL 34", Cc),
    l("CC35", "CONTROL 35", Cc),
    l("CC36", "CONTROL 36", Cc),
    l("CC37", "CONTROL 37", Cc),
    l("CC38", "CONTROL 38", Cc),
    l("CC39", "CONTROL 39", Cc),
    l("CC40", "CONTROL 40", Cc),
    l("CC41", "CONTROL 41", Cc),
    l("CC42", "CONTROL 42", Cc),
    l("CC43", "CONTROL 43", Cc),
    l("CC44", "CONTROL 44", Cc),
    l("CC45", "CONTROL 45", Cc),
    l("CC46", "CONTROL 46", Cc),
    l("CC47", "CONTROL 47", Cc),
    l("CC48", "CONTROL 48", Cc),
    l("CC49", "CONTROL 49", Cc),
    l("CC50", "CONTROL 50", Cc),
    l("CC51", "CONTROL 51", Cc),
    l("CC52", "CONTROL 52", Cc),
    l("CC53", "CONTROL 53", Cc),
    l("CC54", "CONTROL 54", Cc),
    l("CC55", "CONTROL 55", Cc),
    l("CC56", "CONTROL 56", Cc),
    l("CC57", "CONTROL 57", Cc),
    l("CC58", "CONTROL 58", Cc),
    l("CC59", "CONTROL 59", Cc),
    l("CC60", "CONTROL 60", Cc),
    l("CC61", "CONTROL 61", Cc),
    l("CC62", "CONTROL 62", Cc),
    l("CC63", "CONTROL 63", Cc),
    l("CC64", "HOLD PEDAL", Cc),
    l("CC65", "CONTROL 65", Cc),
    l("CC66", "CONTROL 66", Cc),
    l("CC67", "CONTROL 67", Cc),
    l("CC68", "CONTROL 68", Cc),
    l("CC69", "CONTROL 69", Cc),
    l("CC70", "CONTROL 70", Cc),
    l("CC71", "CONTROL 71", Cc),
    l("CC72", "CONTROL 72", Cc),
    l("CC73", "CONTROL 73", Cc),
    l("CC74", "CONTROL 74", Cc),
    l("CC75", "CONTROL 75", Cc),
    l("CC76", "CONTROL 76", Cc),
    l("CC77", "CONTROL 77", Cc),
    l("CC78", "CONTROL 78", Cc),
    l("CC79", "CONTROL 79", Cc),
    l("CC80", "CONTROL 80", Cc),
    l("CC81", "CONTROL 81", Cc),
    l("CC82", "CONTROL 82", Cc),
    l("CC83", "CONTROL 83", Cc),
    l("CC84", "CONTROL 84", Cc),
    l("CC85", "CONTROL 85", Cc),
    l("CC86", "CONTROL 86", Cc),
    l("CC87", "CONTROL 87", Cc),
    l("CC88", "CONTROL 88", Cc),
    l("CC89", "CONTROL 89", Cc),
    l("CC90", "CONTROL 90", Cc),
    l("CC91", "CONTROL 91", Cc),
    l("CC92", "CONTROL 92", Cc),
    l("CC93", "CONTROL 93", Cc),
    l("CC94", "CONTROL 94", Cc),
    l("CC95", "CONTROL 95", Cc),
    l("BEND", "PITCH BEND", BendAft),
    l("AFT", "AFTERTOUCH", BendAft),
    l("+PAD-X", "PAD X, POSITIVE", Controllers),
    l("+PAD-Y", "PAD Y, POSITIVE", Controllers),
    l("PAD-X", "PAD X", Controllers),
    l("PAD-Y", "PAD Y", Controllers),
    l("TRIP-R", "TRIP RADIUS · NOT DRIVEN", Controllers),
    l("BEAM-L", "BEAM, LEFT", Controllers),
    l("BEAM-R", "BEAM, RIGHT", Controllers),
    l("KNOB1", "C1", Controllers),
    l("KNOB2", "C2", Controllers),
    l("VELO", "VELOCITY", VeloKey),
    l("KEYF", "KEY FOLLOW", VeloKey),
];

/// Destinations whose sense RANDOM keeps to `-31..=63`: the oscillator 1 and 2 and TVA levels.
pub(crate) const LEVEL_DESTS: [u8; 3] = [4, 25, 65];
/// Destinations whose sense RANDOM keeps to `-12..=12`: the oscillator 1 and 2 pitches.
pub(crate) const PITCH_DESTS: [u8; 2] = [1, 22];

pub(crate) const DESTS: [Label; 79] = [
    l("OFF", "", Off),
    l("OSC1-PITCH", "OSC 1 · PITCH", Osc1),
    l("OSC1-TIME/PW", "OSC 1 · TIME / PW", Osc1),
    l("OSC1-FMT/FAT", "OSC 1 · FORMANT / FAT", Osc1),
    l("OSC1-LVL", "OSC 1 · LEVEL", Osc1),
    l("OSC1-PENV-ATK", "OSC 1 · PITCH ENV ATTACK", Osc1),
    l("OSC1-PENV-DCY", "OSC 1 · PITCH ENV DECAY", Osc1),
    l("OSC1-PENV-REL", "OSC 1 · PITCH ENV RELEASE", Osc1),
    l("OSC1-TENV-ATK", "OSC 1 · TIME ENV ATTACK", Osc1),
    l("OSC1-TENV-DCY", "OSC 1 · TIME ENV DECAY", Osc1),
    l("OSC1-TENV-REL", "OSC 1 · TIME ENV RELEASE", Osc1),
    l("OSC1-FENV-ATK", "OSC 1 · FORMANT ENV ATTACK", Osc1),
    l("OSC1-FENV-DCY", "OSC 1 · FORMANT ENV DECAY", Osc1),
    l("OSC1-FENV-REL", "OSC 1 · FORMANT ENV RELEASE", Osc1),
    l("OSC1-AENV-ATK", "OSC 1 · AMP ENV ATTACK", Osc1),
    l("OSC1-AENV-DCY", "OSC 1 · AMP ENV DECAY", Osc1),
    l("OSC1-AENV-REL", "OSC 1 · AMP ENV RELEASE", Osc1),
    l("OSC1-LFO-RATE", "OSC 1 · LFO RATE", Osc1),
    l("OSC1-LFO-PCH", "OSC 1 · PITCH LFO", Osc1),
    l("OSC1-LFO-TM/PW", "OSC 1 · TIME / PW LFO", Osc1),
    l("OSC1-LFO-FR/FT", "OSC 1 · FORMANT / FAT LFO", Osc1),
    l("OSC1-LFO-LVL", "OSC 1 · LEVEL LFO", Osc1),
    l("OSC2-PITCH", "OSC 2 · PITCH", Osc2),
    l("OSC2-TIME/PW", "OSC 2 · TIME / PW", Osc2),
    l("OSC2-FMT/FAT", "OSC 2 · FORMANT / FAT", Osc2),
    l("OSC2-LVL", "OSC 2 · LEVEL", Osc2),
    l("OSC2-PENV-ATK", "OSC 2 · PITCH ENV ATTACK", Osc2),
    l("OSC2-PENV-DCY", "OSC 2 · PITCH ENV DECAY", Osc2),
    l("OSC2-PENV-REL", "OSC 2 · PITCH ENV RELEASE", Osc2),
    l("OSC2-TENV-ATK", "OSC 2 · TIME ENV ATTACK", Osc2),
    l("OSC2-TENV-DCY", "OSC 2 · TIME ENV DECAY", Osc2),
    l("OSC2-TENV-REL", "OSC 2 · TIME ENV RELEASE", Osc2),
    l("OSC2-FENV-ATK", "OSC 2 · FORMANT ENV ATTACK", Osc2),
    l("OSC2-FENV-DCY", "OSC 2 · FORMANT ENV DECAY", Osc2),
    l("OSC2-FENV-REL", "OSC 2 · FORMANT ENV RELEASE", Osc2),
    l("OSC2-AENV-ATK", "OSC 2 · AMP ENV ATTACK", Osc2),
    l("OSC2-AENV-DCY", "OSC 2 · AMP ENV DECAY", Osc2),
    l("OSC2-AENV-REL", "OSC 2 · AMP ENV RELEASE", Osc2),
    l("OSC2-LFO-RATE", "OSC 2 · LFO RATE", Osc2),
    l("OSC2-LFO-PCH", "OSC 2 · PITCH LFO", Osc2),
    l("OSC2-LFO-TM/PW", "OSC 2 · TIME / PW LFO", Osc2),
    l("OSC2-LFO-FR/FT", "OSC 2 · FORMANT / FAT LFO", Osc2),
    l("OSC2-LFO-LVL", "OSC 2 · LEVEL LFO", Osc2),
    l("CSM1-PRM1", "COSM 1 · PARAM 1", Cosm1),
    l("CSM1-PRM2", "COSM 1 · PARAM 2", Cosm1),
    l("CSM1-ENV1-ATK", "COSM 1 · ENV 1 ATTACK", Cosm1),
    l("CSM1-ENV1-DCY", "COSM 1 · ENV 1 DECAY", Cosm1),
    l("CSM1-ENV1-REL", "COSM 1 · ENV 1 RELEASE", Cosm1),
    l("CSM1-ENV2-ATK", "COSM 1 · ENV 2 ATTACK", Cosm1),
    l("CSM1-ENV2-DCY", "COSM 1 · ENV 2 DECAY", Cosm1),
    l("CSM1-ENV2-REL", "COSM 1 · ENV 2 RELEASE", Cosm1),
    l("CSM1-LFO-RATE", "COSM 1 · LFO RATE", Cosm1),
    l("CSM1-LFO-PRM1", "COSM 1 · PARAM 1 LFO", Cosm1),
    l("CSM1-LFO-PRM2", "COSM 1 · PARAM 2 LFO", Cosm1),
    l("CSM2-PRM1", "COSM 2 · PARAM 1", Cosm2),
    l("CSM2-PRM2", "COSM 2 · PARAM 2", Cosm2),
    l("CSM2-ENV1-ATK", "COSM 2 · ENV 1 ATTACK", Cosm2),
    l("CSM2-ENV1-DCY", "COSM 2 · ENV 1 DECAY", Cosm2),
    l("CSM2-ENV1-REL", "COSM 2 · ENV 1 RELEASE", Cosm2),
    l("CSM2-ENV2-ATK", "COSM 2 · ENV 2 ATTACK", Cosm2),
    l("CSM2-ENV2-DCY", "COSM 2 · ENV 2 DECAY", Cosm2),
    l("CSM2-ENV2-REL", "COSM 2 · ENV 2 RELEASE", Cosm2),
    l("CSM2-LFO-RATE", "COSM 2 · LFO RATE", Cosm2),
    l("CSM2-LFO-PRM1", "COSM 2 · PARAM 1 LFO", Cosm2),
    l("CSM2-LFO-PRM2", "COSM 2 · PARAM 2 LFO", Cosm2),
    l("TVA-LVL", "AMP · LEVEL", Amp),
    l("TVA-ENV-ATK", "AMP · ENV ATTACK", Amp),
    l("TVA-ENV-DCY", "AMP · ENV DECAY", Amp),
    l("TVA-ENV-REL", "AMP · ENV RELEASE", Amp),
    l("TVA-LFO-RATE", "AMP · LFO RATE", Amp),
    l("TVA-LFO-LVL", "AMP · LEVEL LFO", Amp),
    l("TVA-LFO-PAN", "AMP · PAN LFO", Amp),
    l("MFX-SEND", "MFX SEND", Fx),
    l("CHO-SEND", "CHORUS SEND", Fx),
    l("REV-SEND", "REVERB SEND", Fx),
    l("MFX1", "MFX · CONTROL 1", Fx),
    l("MFX2", "MFX · CONTROL 2", Fx),
    l("MFX3", "MFX · CONTROL 3", Fx),
    l("TVA-PAN", "AMP · PAN", Amp),
];

/// The label for a source value, or `None` past the end of the table.
pub(crate) fn source(v: u8) -> Option<&'static Label> {
    SOURCES.get(usize::from(v))
}

/// The label for a destination value, or `None` past the end of the table.
pub(crate) fn dest(v: u8) -> Option<&'static Label> {
    DESTS.get(usize::from(v))
}

/// The host controller that drives a matrix source, if one does.
#[allow(dead_code)] // used by the MATRIX page
pub(crate) fn source_controller(v: u8) -> Option<Controller> {
    match v {
        105 => Some(Controller::C1),
        106 => Some(Controller::C2),
        98 | 100 => Some(Controller::PadX),
        99 | 101 => Some(Controller::PadY),
        103 | 104 => Some(Controller::Beam),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sense_range_destinations_are_the_levels_and_pitches() {
        let shorts = |ids: &[u8]| ids.iter().map(|&d| DESTS[usize::from(d)].short).collect::<Vec<_>>();
        assert_eq!(shorts(&LEVEL_DESTS), ["OSC1-LVL", "OSC2-LVL", "TVA-LVL"]);
        assert_eq!(shorts(&PITCH_DESTS), ["OSC1-PITCH", "OSC2-PITCH"]);
    }

    use super::*;
    use std::collections::HashSet;

    #[test]
    fn there_are_109_sources_and_79_destinations() {
        assert_eq!(SOURCES.len(), 109);
        assert_eq!(DESTS.len(), 79);
        assert_eq!(SOURCES[0].short, "OFF");
        assert_eq!(DESTS[0].short, "OFF");
    }

    #[test]
    fn values_past_the_end_have_no_label() {
        assert!(source(109).is_none());
        assert!(source(255).is_none());
        assert!(dest(79).is_none());
    }

    #[test]
    fn source_values_are_cc_numbers() {
        for v in (1..=95usize).filter(|&v| v != 32) {
            assert_eq!(SOURCES[v].short, format!("CC{v:02}").as_str(), "source {v}");
        }
        assert_eq!(SOURCES[32].group, Group::Off);
        assert_eq!(SOURCES[105].short, "KNOB1");
        assert_eq!(SOURCES[108].short, "KEYF");
    }

    #[test]
    fn empty_words_are_exactly_empty() {
        assert_eq!(SOURCES[0].words, "");
        assert_eq!(SOURCES[32].words, "");
        assert_eq!(DESTS[0].words, "");
    }

    #[test]
    fn destination_groups_start_where_the_firmware_blocks_start() {
        let expected = [
            (1, Group::Osc1),
            (21, Group::Osc1),
            (22, Group::Osc2),
            (42, Group::Osc2),
            (43, Group::Cosm1),
            (53, Group::Cosm1),
            (54, Group::Cosm2),
            (64, Group::Cosm2),
            (65, Group::Amp),
            (71, Group::Amp),
            (72, Group::Fx),
            (77, Group::Fx),
            (78, Group::Amp),
        ];
        for (v, group) in expected {
            assert_eq!(DESTS[v].group, group, "dest {v}");
        }
    }

    #[test]
    fn every_short_label_is_unique() {
        let sources: HashSet<&str> = SOURCES
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != 32)
            .map(|(_, l)| l.short)
            .collect();
        assert_eq!(sources.len(), SOURCES.len() - 1);

        let dests: HashSet<&str> = DESTS.iter().map(|l| l.short).collect();
        assert_eq!(dests.len(), DESTS.len());
    }

    #[test]
    fn controllers_map_to_their_sources() {
        assert_eq!(source_controller(105), Some(Controller::C1));
        assert_eq!(source_controller(106), Some(Controller::C2));
        assert_eq!(source_controller(98), Some(Controller::PadX));
        assert_eq!(source_controller(100), Some(Controller::PadX));
        assert_eq!(source_controller(99), Some(Controller::PadY));
        assert_eq!(source_controller(101), Some(Controller::PadY));
        assert_eq!(source_controller(103), Some(Controller::Beam));
        assert_eq!(source_controller(104), Some(Controller::Beam));
        assert_eq!(source_controller(102), None);
        assert_eq!(source_controller(1), None);
    }
}
