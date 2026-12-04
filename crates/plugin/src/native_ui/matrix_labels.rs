//! Short and long labels for the matrix sources and destinations shown on the HD MATRIX page.
//!
//! A source value is the CC number for `1..=95` (32 is a hole the firmware shows as `OFF`) and the
//! named sources above that. A destination value indexes the measured destination list.

use vxt_engine::controllers::Controller;

/// Section a matrix label belongs to, in the order the page lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // used by the MATRIX page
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
#[allow(dead_code)] // used by the MATRIX page
pub(crate) struct Label {
    pub short: &'static str,
    pub words: &'static str,
    pub group: Group,
}

/// Source labels, indexed by source value `0..=108`.
#[allow(dead_code)] // used by the MATRIX page
pub(crate) const SOURCES: [Label; 109] = [
    Label {
        short: "OFF",
        words: "",
        group: Group::Off,
    },
    Label {
        short: "CC01",
        words: "MOD WHEEL",
        group: Group::Cc,
    },
    Label {
        short: "CC02",
        words: "BREATH",
        group: Group::Cc,
    },
    Label {
        short: "CC03",
        words: "CONTROL 3",
        group: Group::Cc,
    },
    Label {
        short: "CC04",
        words: "FOOT",
        group: Group::Cc,
    },
    Label {
        short: "CC05",
        words: "CONTROL 5",
        group: Group::Cc,
    },
    Label {
        short: "CC06",
        words: "CONTROL 6",
        group: Group::Cc,
    },
    Label {
        short: "CC07",
        words: "VOLUME",
        group: Group::Cc,
    },
    Label {
        short: "CC08",
        words: "CONTROL 8",
        group: Group::Cc,
    },
    Label {
        short: "CC09",
        words: "CONTROL 9",
        group: Group::Cc,
    },
    Label {
        short: "CC10",
        words: "PAN",
        group: Group::Cc,
    },
    Label {
        short: "CC11",
        words: "EXPRESSION",
        group: Group::Cc,
    },
    Label {
        short: "CC12",
        words: "CONTROL 12",
        group: Group::Cc,
    },
    Label {
        short: "CC13",
        words: "CONTROL 13",
        group: Group::Cc,
    },
    Label {
        short: "CC14",
        words: "CONTROL 14",
        group: Group::Cc,
    },
    Label {
        short: "CC15",
        words: "CONTROL 15",
        group: Group::Cc,
    },
    Label {
        short: "CC16",
        words: "CONTROL 16",
        group: Group::Cc,
    },
    Label {
        short: "CC17",
        words: "CONTROL 17",
        group: Group::Cc,
    },
    Label {
        short: "CC18",
        words: "CONTROL 18",
        group: Group::Cc,
    },
    Label {
        short: "CC19",
        words: "CONTROL 19",
        group: Group::Cc,
    },
    Label {
        short: "CC20",
        words: "CONTROL 20",
        group: Group::Cc,
    },
    Label {
        short: "CC21",
        words: "CONTROL 21",
        group: Group::Cc,
    },
    Label {
        short: "CC22",
        words: "CONTROL 22",
        group: Group::Cc,
    },
    Label {
        short: "CC23",
        words: "CONTROL 23",
        group: Group::Cc,
    },
    Label {
        short: "CC24",
        words: "CONTROL 24",
        group: Group::Cc,
    },
    Label {
        short: "CC25",
        words: "CONTROL 25",
        group: Group::Cc,
    },
    Label {
        short: "CC26",
        words: "CONTROL 26",
        group: Group::Cc,
    },
    Label {
        short: "CC27",
        words: "CONTROL 27",
        group: Group::Cc,
    },
    Label {
        short: "CC28",
        words: "CONTROL 28",
        group: Group::Cc,
    },
    Label {
        short: "CC29",
        words: "CONTROL 29",
        group: Group::Cc,
    },
    Label {
        short: "CC30",
        words: "CONTROL 30",
        group: Group::Cc,
    },
    Label {
        short: "CC31",
        words: "CONTROL 31",
        group: Group::Cc,
    },
    Label {
        short: "OFF",
        words: "",
        group: Group::Off,
    },
    Label {
        short: "CC33",
        words: "CONTROL 33",
        group: Group::Cc,
    },
    Label {
        short: "CC34",
        words: "CONTROL 34",
        group: Group::Cc,
    },
    Label {
        short: "CC35",
        words: "CONTROL 35",
        group: Group::Cc,
    },
    Label {
        short: "CC36",
        words: "CONTROL 36",
        group: Group::Cc,
    },
    Label {
        short: "CC37",
        words: "CONTROL 37",
        group: Group::Cc,
    },
    Label {
        short: "CC38",
        words: "CONTROL 38",
        group: Group::Cc,
    },
    Label {
        short: "CC39",
        words: "CONTROL 39",
        group: Group::Cc,
    },
    Label {
        short: "CC40",
        words: "CONTROL 40",
        group: Group::Cc,
    },
    Label {
        short: "CC41",
        words: "CONTROL 41",
        group: Group::Cc,
    },
    Label {
        short: "CC42",
        words: "CONTROL 42",
        group: Group::Cc,
    },
    Label {
        short: "CC43",
        words: "CONTROL 43",
        group: Group::Cc,
    },
    Label {
        short: "CC44",
        words: "CONTROL 44",
        group: Group::Cc,
    },
    Label {
        short: "CC45",
        words: "CONTROL 45",
        group: Group::Cc,
    },
    Label {
        short: "CC46",
        words: "CONTROL 46",
        group: Group::Cc,
    },
    Label {
        short: "CC47",
        words: "CONTROL 47",
        group: Group::Cc,
    },
    Label {
        short: "CC48",
        words: "CONTROL 48",
        group: Group::Cc,
    },
    Label {
        short: "CC49",
        words: "CONTROL 49",
        group: Group::Cc,
    },
    Label {
        short: "CC50",
        words: "CONTROL 50",
        group: Group::Cc,
    },
    Label {
        short: "CC51",
        words: "CONTROL 51",
        group: Group::Cc,
    },
    Label {
        short: "CC52",
        words: "CONTROL 52",
        group: Group::Cc,
    },
    Label {
        short: "CC53",
        words: "CONTROL 53",
        group: Group::Cc,
    },
    Label {
        short: "CC54",
        words: "CONTROL 54",
        group: Group::Cc,
    },
    Label {
        short: "CC55",
        words: "CONTROL 55",
        group: Group::Cc,
    },
    Label {
        short: "CC56",
        words: "CONTROL 56",
        group: Group::Cc,
    },
    Label {
        short: "CC57",
        words: "CONTROL 57",
        group: Group::Cc,
    },
    Label {
        short: "CC58",
        words: "CONTROL 58",
        group: Group::Cc,
    },
    Label {
        short: "CC59",
        words: "CONTROL 59",
        group: Group::Cc,
    },
    Label {
        short: "CC60",
        words: "CONTROL 60",
        group: Group::Cc,
    },
    Label {
        short: "CC61",
        words: "CONTROL 61",
        group: Group::Cc,
    },
    Label {
        short: "CC62",
        words: "CONTROL 62",
        group: Group::Cc,
    },
    Label {
        short: "CC63",
        words: "CONTROL 63",
        group: Group::Cc,
    },
    Label {
        short: "CC64",
        words: "HOLD PEDAL",
        group: Group::Cc,
    },
    Label {
        short: "CC65",
        words: "CONTROL 65",
        group: Group::Cc,
    },
    Label {
        short: "CC66",
        words: "CONTROL 66",
        group: Group::Cc,
    },
    Label {
        short: "CC67",
        words: "CONTROL 67",
        group: Group::Cc,
    },
    Label {
        short: "CC68",
        words: "CONTROL 68",
        group: Group::Cc,
    },
    Label {
        short: "CC69",
        words: "CONTROL 69",
        group: Group::Cc,
    },
    Label {
        short: "CC70",
        words: "CONTROL 70",
        group: Group::Cc,
    },
    Label {
        short: "CC71",
        words: "CONTROL 71",
        group: Group::Cc,
    },
    Label {
        short: "CC72",
        words: "CONTROL 72",
        group: Group::Cc,
    },
    Label {
        short: "CC73",
        words: "CONTROL 73",
        group: Group::Cc,
    },
    Label {
        short: "CC74",
        words: "CONTROL 74",
        group: Group::Cc,
    },
    Label {
        short: "CC75",
        words: "CONTROL 75",
        group: Group::Cc,
    },
    Label {
        short: "CC76",
        words: "CONTROL 76",
        group: Group::Cc,
    },
    Label {
        short: "CC77",
        words: "CONTROL 77",
        group: Group::Cc,
    },
    Label {
        short: "CC78",
        words: "CONTROL 78",
        group: Group::Cc,
    },
    Label {
        short: "CC79",
        words: "CONTROL 79",
        group: Group::Cc,
    },
    Label {
        short: "CC80",
        words: "CONTROL 80",
        group: Group::Cc,
    },
    Label {
        short: "CC81",
        words: "CONTROL 81",
        group: Group::Cc,
    },
    Label {
        short: "CC82",
        words: "CONTROL 82",
        group: Group::Cc,
    },
    Label {
        short: "CC83",
        words: "CONTROL 83",
        group: Group::Cc,
    },
    Label {
        short: "CC84",
        words: "CONTROL 84",
        group: Group::Cc,
    },
    Label {
        short: "CC85",
        words: "CONTROL 85",
        group: Group::Cc,
    },
    Label {
        short: "CC86",
        words: "CONTROL 86",
        group: Group::Cc,
    },
    Label {
        short: "CC87",
        words: "CONTROL 87",
        group: Group::Cc,
    },
    Label {
        short: "CC88",
        words: "CONTROL 88",
        group: Group::Cc,
    },
    Label {
        short: "CC89",
        words: "CONTROL 89",
        group: Group::Cc,
    },
    Label {
        short: "CC90",
        words: "CONTROL 90",
        group: Group::Cc,
    },
    Label {
        short: "CC91",
        words: "CONTROL 91",
        group: Group::Cc,
    },
    Label {
        short: "CC92",
        words: "CONTROL 92",
        group: Group::Cc,
    },
    Label {
        short: "CC93",
        words: "CONTROL 93",
        group: Group::Cc,
    },
    Label {
        short: "CC94",
        words: "CONTROL 94",
        group: Group::Cc,
    },
    Label {
        short: "CC95",
        words: "CONTROL 95",
        group: Group::Cc,
    },
    Label {
        short: "BEND",
        words: "PITCH BEND",
        group: Group::BendAft,
    },
    Label {
        short: "AFT",
        words: "AFTERTOUCH",
        group: Group::BendAft,
    },
    Label {
        short: "+PAD-X",
        words: "PAD X, POSITIVE",
        group: Group::Controllers,
    },
    Label {
        short: "+PAD-Y",
        words: "PAD Y, POSITIVE",
        group: Group::Controllers,
    },
    Label {
        short: "PAD-X",
        words: "PAD X",
        group: Group::Controllers,
    },
    Label {
        short: "PAD-Y",
        words: "PAD Y",
        group: Group::Controllers,
    },
    Label {
        short: "TRIP-R",
        words: "TIME TRIP RADIUS",
        group: Group::Controllers,
    },
    Label {
        short: "BEAM-L",
        words: "BEAM, LEFT",
        group: Group::Controllers,
    },
    Label {
        short: "BEAM-R",
        words: "BEAM, RIGHT",
        group: Group::Controllers,
    },
    Label {
        short: "KNOB1",
        words: "C1",
        group: Group::Controllers,
    },
    Label {
        short: "KNOB2",
        words: "C2",
        group: Group::Controllers,
    },
    Label {
        short: "VELO",
        words: "VELOCITY",
        group: Group::VeloKey,
    },
    Label {
        short: "KEYF",
        words: "KEY FOLLOW",
        group: Group::VeloKey,
    },
];

#[allow(dead_code)] // used by the MATRIX page
pub(crate) const DESTS: [Label; 79] = [
    Label {
        short: "OFF",
        words: "",
        group: Group::Off,
    },
    Label {
        short: "OSC1-PITCH",
        words: "OSC 1 · PITCH",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-TIME/PW",
        words: "OSC 1 · TIME / PW",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-FMT/FAT",
        words: "OSC 1 · FORMANT / FAT",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-LVL",
        words: "OSC 1 · LEVEL",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-PENV-ATK",
        words: "OSC 1 · PITCH ENV ATTACK",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-PENV-DCY",
        words: "OSC 1 · PITCH ENV DECAY",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-PENV-REL",
        words: "OSC 1 · PITCH ENV RELEASE",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-TENV-ATK",
        words: "OSC 1 · TIME ENV ATTACK",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-TENV-DCY",
        words: "OSC 1 · TIME ENV DECAY",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-TENV-REL",
        words: "OSC 1 · TIME ENV RELEASE",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-FENV-ATK",
        words: "OSC 1 · FORMANT ENV ATTACK",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-FENV-DCY",
        words: "OSC 1 · FORMANT ENV DECAY",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-FENV-REL",
        words: "OSC 1 · FORMANT ENV RELEASE",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-AENV-ATK",
        words: "OSC 1 · AMP ENV ATTACK",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-AENV-DCY",
        words: "OSC 1 · AMP ENV DECAY",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-AENV-REL",
        words: "OSC 1 · AMP ENV RELEASE",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-LFO-RATE",
        words: "OSC 1 · LFO RATE",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-LFO-PCH",
        words: "OSC 1 · PITCH LFO",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-LFO-TM/PW",
        words: "OSC 1 · TIME / PW LFO",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-LFO-FR/FT",
        words: "OSC 1 · FORMANT / FAT LFO",
        group: Group::Osc1,
    },
    Label {
        short: "OSC1-LFO-LVL",
        words: "OSC 1 · LEVEL LFO",
        group: Group::Osc1,
    },
    Label {
        short: "OSC2-PITCH",
        words: "OSC 2 · PITCH",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-TIME/PW",
        words: "OSC 2 · TIME / PW",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-FMT/FAT",
        words: "OSC 2 · FORMANT / FAT",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-LVL",
        words: "OSC 2 · LEVEL",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-PENV-ATK",
        words: "OSC 2 · PITCH ENV ATTACK",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-PENV-DCY",
        words: "OSC 2 · PITCH ENV DECAY",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-PENV-REL",
        words: "OSC 2 · PITCH ENV RELEASE",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-TENV-ATK",
        words: "OSC 2 · TIME ENV ATTACK",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-TENV-DCY",
        words: "OSC 2 · TIME ENV DECAY",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-TENV-REL",
        words: "OSC 2 · TIME ENV RELEASE",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-FENV-ATK",
        words: "OSC 2 · FORMANT ENV ATTACK",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-FENV-DCY",
        words: "OSC 2 · FORMANT ENV DECAY",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-FENV-REL",
        words: "OSC 2 · FORMANT ENV RELEASE",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-AENV-ATK",
        words: "OSC 2 · AMP ENV ATTACK",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-AENV-DCY",
        words: "OSC 2 · AMP ENV DECAY",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-AENV-REL",
        words: "OSC 2 · AMP ENV RELEASE",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-LFO-RATE",
        words: "OSC 2 · LFO RATE",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-LFO-PCH",
        words: "OSC 2 · PITCH LFO",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-LFO-TM/PW",
        words: "OSC 2 · TIME / PW LFO",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-LFO-FR/FT",
        words: "OSC 2 · FORMANT / FAT LFO",
        group: Group::Osc2,
    },
    Label {
        short: "OSC2-LFO-LVL",
        words: "OSC 2 · LEVEL LFO",
        group: Group::Osc2,
    },
    Label {
        short: "CSM1-PRM1",
        words: "COSM 1 · PARAM 1",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-PRM2",
        words: "COSM 1 · PARAM 2",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-ENV1-ATK",
        words: "COSM 1 · ENV 1 ATTACK",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-ENV1-DCY",
        words: "COSM 1 · ENV 1 DECAY",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-ENV1-REL",
        words: "COSM 1 · ENV 1 RELEASE",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-ENV2-ATK",
        words: "COSM 1 · ENV 2 ATTACK",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-ENV2-DCY",
        words: "COSM 1 · ENV 2 DECAY",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-ENV2-REL",
        words: "COSM 1 · ENV 2 RELEASE",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-LFO-RATE",
        words: "COSM 1 · LFO RATE",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-LFO-PRM1",
        words: "COSM 1 · PARAM 1 LFO",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM1-LFO-PRM2",
        words: "COSM 1 · PARAM 2 LFO",
        group: Group::Cosm1,
    },
    Label {
        short: "CSM2-PRM1",
        words: "COSM 2 · PARAM 1",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-PRM2",
        words: "COSM 2 · PARAM 2",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-ENV1-ATK",
        words: "COSM 2 · ENV 1 ATTACK",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-ENV1-DCY",
        words: "COSM 2 · ENV 1 DECAY",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-ENV1-REL",
        words: "COSM 2 · ENV 1 RELEASE",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-ENV2-ATK",
        words: "COSM 2 · ENV 2 ATTACK",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-ENV2-DCY",
        words: "COSM 2 · ENV 2 DECAY",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-ENV2-REL",
        words: "COSM 2 · ENV 2 RELEASE",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-LFO-RATE",
        words: "COSM 2 · LFO RATE",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-LFO-PRM1",
        words: "COSM 2 · PARAM 1 LFO",
        group: Group::Cosm2,
    },
    Label {
        short: "CSM2-LFO-PRM2",
        words: "COSM 2 · PARAM 2 LFO",
        group: Group::Cosm2,
    },
    Label {
        short: "TVA-LVL",
        words: "AMP · LEVEL",
        group: Group::Amp,
    },
    Label {
        short: "TVA-ENV-ATK",
        words: "AMP · ENV ATTACK",
        group: Group::Amp,
    },
    Label {
        short: "TVA-ENV-DCY",
        words: "AMP · ENV DECAY",
        group: Group::Amp,
    },
    Label {
        short: "TVA-ENV-REL",
        words: "AMP · ENV RELEASE",
        group: Group::Amp,
    },
    Label {
        short: "TVA-LFO-RATE",
        words: "AMP · LFO RATE",
        group: Group::Amp,
    },
    Label {
        short: "TVA-LFO-LVL",
        words: "AMP · LEVEL LFO",
        group: Group::Amp,
    },
    Label {
        short: "TVA-LFO-PAN",
        words: "AMP · PAN LFO",
        group: Group::Amp,
    },
    Label {
        short: "MFX-SEND",
        words: "MFX SEND",
        group: Group::Fx,
    },
    Label {
        short: "CHO-SEND",
        words: "CHORUS SEND",
        group: Group::Fx,
    },
    Label {
        short: "REV-SEND",
        words: "REVERB SEND",
        group: Group::Fx,
    },
    Label {
        short: "MFX1",
        words: "MFX · CONTROL 1",
        group: Group::Fx,
    },
    Label {
        short: "MFX2",
        words: "MFX · CONTROL 2",
        group: Group::Fx,
    },
    Label {
        short: "MFX3",
        words: "MFX · CONTROL 3",
        group: Group::Fx,
    },
    Label {
        short: "TVA-PAN",
        words: "AMP · PAN",
        group: Group::Amp,
    },
];

/// The label for a source value, or `None` past the end of the table.
#[allow(dead_code)] // used by the MATRIX page
pub(crate) fn source(v: u8) -> Option<&'static Label> {
    SOURCES.get(usize::from(v))
}

/// The label for a destination value, or `None` past the end of the table.
#[allow(dead_code)] // used by the MATRIX page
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
        assert_eq!(SOURCES[31].short, "CC31");
        assert_eq!(SOURCES[32].group, Group::Off);
        assert_eq!(SOURCES[33].short, "CC33");
        assert_eq!(SOURCES[95].short, "CC95");
        assert_eq!(SOURCES[105].short, "KNOB1");
        assert_eq!(SOURCES[108].short, "KEYF");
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
