//! V-Synth `.p00` patch files: the 32-byte header plus the bit-packed patch body the OS keeps in
//! each user patch slot. Parsing only; the worker writes the body with `synth_state::write_user_slot`.

use crate::synth_state;

/// Length of one patch body: the packed bytes the OS keeps per user patch slot.
pub const BODY_LEN: usize = 0x14FA;
/// Length of a `.p00` file: the 32-byte header plus the body.
pub const FILE_LEN: usize = 0x20 + BODY_LEN;

/// One `.p00` file read into its patch slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchFile {
    /// The 0-based patch slot, from the file name's number (`005 Orbit.p00` is slot 4).
    pub slot: u16,
    /// The patch body, `BODY_LEN` bytes.
    pub body: Vec<u8>,
}

/// Why a file cannot be loaded as a patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum P00Error {
    WrongSize,
    NotPatch,
    NoNumber,
}

impl std::fmt::Display for P00Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::WrongSize => "The file is not the size of a V-Synth patch.",
            Self::NotPatch => "This is not a V-Synth patch (.p00) file.",
            Self::NoNumber => "The file name does not start with a patch number (001–512).",
        })
    }
}

/// What the worker did with a [`PatchFile`] load, read back by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchLoadResult {
    /// This many patches were written into their slots and selected.
    Loaded(usize),
    /// The running system is not the V-Synth OS, so there is nowhere to load them.
    NotVSynth,
    /// The V-Synth OS runs, but its patch RAM is not where the plugin expects it. Nothing was written.
    UnknownLayout,
}

/// Parse one `.p00` file. `file_name` supplies the patch number; `bytes` must be a whole file.
///
/// # Errors
/// [`P00Error::WrongSize`] unless `bytes` is `FILE_LEN` long, [`P00Error::NotPatch`] when the header
/// magic does not match, [`P00Error::NoNumber`] when the name does not start with a number from 001 to 512.
pub fn parse(file_name: &str, bytes: &[u8]) -> Result<PatchFile, P00Error> {
    if bytes.len() != FILE_LEN {
        return Err(P00Error::WrongSize);
    }
    if bytes[2..6] != *b"SVD0" || bytes[16..24] != *b"PATaKATE" || bytes[28..32] != [0x00, 0x00, 0x14, 0xFA] {
        return Err(P00Error::NotPatch);
    }
    let (slot, _) = synth_state::parse_patch_filename(file_name).ok_or(P00Error::NoNumber)?;
    Ok(PatchFile { slot, body: bytes[0x20..].to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `.p00`-shaped file of `len` bytes with the three header fields `parse` checks.
    fn file(len: usize) -> Vec<u8> {
        let mut bytes = vec![0x5A; len];
        bytes[2..6].copy_from_slice(b"SVD0");
        bytes[16..24].copy_from_slice(b"PATaKATE");
        bytes[28..32].copy_from_slice(&[0x00, 0x00, 0x14, 0xFA]);
        bytes
    }

    #[test]
    fn parse_reads_the_slot_from_the_name_and_keeps_the_body() {
        let bytes = file(FILE_LEN);
        let patch = parse("007 Test.p00", &bytes).expect("valid file");
        assert_eq!(patch.slot, 6);
        assert_eq!(patch.body.len(), BODY_LEN);
        assert_eq!(patch.body[0], bytes[0x20]);
    }

    #[test]
    fn parse_rejects_a_file_of_the_wrong_size() {
        assert_eq!(parse("007 Test.p00", &file(FILE_LEN - 1)), Err(P00Error::WrongSize));
    }

    #[test]
    fn parse_rejects_a_file_without_the_patch_magic() {
        let mut bytes = file(FILE_LEN);
        bytes[2] = b'X';
        assert_eq!(parse("007 Test.p00", &bytes), Err(P00Error::NotPatch));
    }

    #[test]
    fn parse_rejects_a_name_without_a_patch_number() {
        let bytes = file(FILE_LEN);
        assert_eq!(parse("Test.p00", &bytes), Err(P00Error::NoNumber));
        assert_eq!(parse("513 X.p00", &bytes), Err(P00Error::NoNumber));
    }
}
