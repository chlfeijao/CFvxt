//! Loader for official Roland V-Synth and V-Synth XT OS update packages.
//!
//! A package holds two files of interest for one model:
//!
//! * a flash container (`V-Synth.rom` or `V-SynthXT.rom`) that is unpacked
//!   into a NOR flash image mapped at [`FLASH_BASE`];
//! * a disk container (`V-SynthDiskImage.bin` or `V-SynthXTDiskImage.bin`)
//!   whose zlib payload is the logical internal-disk image.
//!
//! The 8-byte magic of each container identifies the model. V-Synth uses
//! `SYRB1` for the flash and `SYSA1` for the disk; V-Synth XT uses `MI004`
//! for both.
//!
//! [`load`] accepts either the official `.zip` or a directory that contains
//! the files, and returns a [`Package`] with the images an emulator needs.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;
use sha2::{Digest, Sha256};

/// Base address of the NOR flash in the V-Synth address map.
pub const FLASH_BASE: u32 = 0xA000_0000;

/// Label of the flash container member, used in errors.
const ROM_LABEL: &str = "V-Synth.rom or V-SynthXT.rom";
/// Label of the disk container member, used in errors.
const DISK_LABEL: &str = "V-SynthDiskImage.bin or V-SynthXTDiskImage.bin";

/// Models in the order used for member selection.
const MODELS: [Model; 2] = [Model::VSynth, Model::VSynthXt];

/// Offset of the main OS block inside the flash image.
const OS_BLOCK_OFFSET: usize = 0x3_0000;

/// Size of one record in the `SYRB1` table.
const SYRB_RECORD_LEN: usize = 16;
/// Offset of the first `SYRB1` record.
const SYRB_TABLE_START: usize = 16;
/// Size of the `SYSA1` header before the zlib stream.
const SYSA_HEADER_LEN: usize = 28;

/// Roland synthesizer model a package targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// Roland V-Synth.
    VSynth,
    /// Roland V-Synth XT.
    VSynthXt,
}

impl Model {
    /// Magic bytes at the start of this model's flash container.
    #[must_use]
    pub const fn rom_magic(self) -> &'static [u8; 8] {
        match self {
            Self::VSynth => b"SYRB1   ",
            Self::VSynthXt => b"MI004   ",
        }
    }

    /// Magic bytes at offset 4 of this model's disk container.
    #[must_use]
    pub const fn disk_magic(self) -> &'static [u8; 8] {
        match self {
            Self::VSynth => b"SYSA1   ",
            Self::VSynthXt => b"MI004   ",
        }
    }

    /// Member name of the flash container in the official package.
    #[must_use]
    pub const fn rom_name(self) -> &'static str {
        match self {
            Self::VSynth => "V-Synth.rom",
            Self::VSynthXt => "V-SynthXT.rom",
        }
    }

    /// Member name of the disk container in the official package.
    #[must_use]
    pub const fn disk_name(self) -> &'static str {
        match self {
            Self::VSynth => "V-SynthDiskImage.bin",
            Self::VSynthXt => "V-SynthXTDiskImage.bin",
        }
    }

    /// Human-readable product name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::VSynth => "V-Synth",
            Self::VSynthXt => "V-Synth XT",
        }
    }
}

/// One record of the `SYRB1` flash table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyrbRecord {
    /// Load address; data records map to flash offset `load_addr - FLASH_BASE`.
    pub load_addr: u32,
    /// Length of the region in bytes.
    pub size: u32,
    /// Expected 16-bit sum of the region bytes (data records only).
    pub sum16: u16,
    /// Record flags. `0` marks a data record; anything else is an erased sector.
    pub flags: u16,
    /// Offset of the region's bytes inside the flash container file.
    pub file_offset: u32,
}

/// A loaded OS update package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Model the package was built for.
    pub model: Model,
    /// NOR flash image; `flash[0]` is address [`FLASH_BASE`].
    pub flash: Vec<u8>,
    /// Logical internal-disk image (FAT volume).
    pub disk: Vec<u8>,
    /// OS version string from the main OS block, if present.
    pub os_version: Option<String>,
    /// Label from [`KNOWN_BUILDS`] if the model and both input SHA-256 digests match.
    pub known_build: Option<&'static str>,
}

/// An official build and the SHA-256 digests of its two package files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownBuild {
    /// Human-readable build name.
    pub label: &'static str,
    /// Model the build belongs to.
    pub model: Model,
    /// SHA-256 of the flash container, lowercase hex.
    pub rom_sha256: &'static str,
    /// SHA-256 of the disk container, lowercase hex.
    pub disk_sha256: &'static str,
}

/// Official builds recognised by [`from_parts`].
pub const KNOWN_BUILDS: &[KnownBuild] = &[
    KnownBuild {
        label: "V-Synth OS 2.00",
        model: Model::VSynth,
        rom_sha256: "693b937ded4d898796eb8a8f3dd7a9fe1ec973782ace264782cf6ef3b287d4f8",
        disk_sha256: "171525290453452458371611b8ff053ff1de5d85413f673e71b520549d8e04e6",
    },
    KnownBuild {
        label: "V-Synth XT OS 2.02",
        model: Model::VSynthXt,
        rom_sha256: "90768ed7d1435600b66109d9af68d7ab994e44507442dfa3fdad143aeb24fea1",
        disk_sha256: "5f975a62a863d28189dc10e5095f20e219e76bdcf66d114de7d0fceed8fbaf01",
    },
];

/// Errors produced while reading or validating an update package.
#[derive(Debug, thiserror::Error)]
pub enum PkgError {
    /// An I/O error while reading the package.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The zip archive could not be read.
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    /// A file does not start with a known magic for its container.
    #[error("{file}: bad magic")]
    BadMagic {
        /// Name of the offending file.
        file: &'static str,
    },
    /// A file ends before its declared structure does.
    #[error("{file}: truncated")]
    Truncated {
        /// Name of the offending file.
        file: &'static str,
    },
    /// A data record's bytes do not sum to its recorded checksum.
    #[error("record {index}: checksum mismatch (expected {expected:#06x}, got {actual:#06x})")]
    Checksum {
        /// Index of the record in the table.
        index: usize,
        /// Checksum stored in the record.
        expected: u16,
        /// Checksum computed over the data.
        actual: u16,
    },
    /// A required member was not found in the package.
    #[error("missing member {0}")]
    MissingMember(&'static str),
    /// The package holds complete file sets for both V-Synth and V-Synth XT.
    #[error("package contains files for both V-Synth and V-Synth XT")]
    AmbiguousPackage,
    /// The flash and disk containers belong to different models.
    #[error("ROM is {rom:?} but disk image is {disk:?}")]
    ModelMismatch {
        /// Model identified by the flash container.
        rom: Model,
        /// Model identified by the disk container.
        disk: Model,
    },
    /// Decompressed data has a different length than declared.
    #[error("size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        /// Length declared by the container.
        expected: usize,
        /// Length actually produced.
        actual: usize,
    },
    /// A container field is inconsistent with the rest of the file.
    #[error("{file}: corrupt structure: {reason}")]
    Corrupt {
        /// Name of the offending file.
        file: &'static str,
        /// Human-readable description of the inconsistency.
        reason: &'static str,
    },
    /// The zlib stream could not be decompressed.
    #[error("zlib decompression failed: {0}")]
    Inflate(std::io::Error),
}

/// Identifies the model from the magic of a flash container.
///
/// Returns `None` if the bytes do not start with a known flash magic.
#[must_use]
pub fn detect_rom_model(rom: &[u8]) -> Option<Model> {
    let magic = rom.get(0..8)?;
    MODELS.into_iter().find(|model| model.rom_magic().as_slice() == magic)
}

/// Identifies the model from the magic of a disk container (offset 4).
fn detect_disk_model(image: &[u8]) -> Option<Model> {
    let magic = image.get(4..12)?;
    MODELS.into_iter().find(|model| model.disk_magic().as_slice() == magic)
}

/// Parses the record table of a flash (`SYRB1` or `MI004`) container.
///
/// The table starts at offset 16 and ends at the smallest `file_offset` among
/// data records, or at the first all-zero record.
///
/// # Errors
///
/// Returns [`PkgError::BadMagic`] if the file does not start with a known
/// flash magic, and [`PkgError::Truncated`] if a data record points past the
/// end of the file.
#[must_use = "the parsed records are the only result of this call"]
pub fn parse_syrb(rom: &[u8]) -> Result<Vec<SyrbRecord>, PkgError> {
    const FILE: &str = ROM_LABEL;
    if rom.len() < SYRB_TABLE_START || detect_rom_model(rom).is_none() {
        return Err(PkgError::BadMagic { file: FILE });
    }

    let mut records = Vec::new();
    let mut end = usize::MAX;
    let mut pos = SYRB_TABLE_START;
    while pos < end && pos + SYRB_RECORD_LEN <= rom.len() {
        let raw = &rom[pos..pos + SYRB_RECORD_LEN];
        if raw.iter().all(|&b| b == 0) {
            break;
        }
        let record = SyrbRecord {
            load_addr: be_u32(&raw[0..4]),
            size: be_u32(&raw[4..8]),
            sum16: be_u16(&raw[8..10]),
            flags: be_u16(&raw[10..12]),
            file_offset: be_u32(&raw[12..16]),
        };
        if record.flags == 0 {
            end = end.min(record.file_offset as usize);
        }
        records.push(record);
        pos += SYRB_RECORD_LEN;
    }

    for record in &records {
        if record.flags == 0 {
            let start = record.file_offset as usize;
            let stop = start + record.size as usize;
            if stop > rom.len() {
                return Err(PkgError::Truncated { file: FILE });
            }
        }
    }
    Ok(records)
}

/// Builds the NOR flash image from a flash container file.
///
/// The image spans from [`FLASH_BASE`] to the end of the highest record, is
/// filled with `0xFF`, and receives every data record after its checksum has
/// been verified.
///
/// # Errors
///
/// Returns any error from [`parse_syrb`], [`PkgError::Corrupt`] if a record
/// lies below [`FLASH_BASE`], and [`PkgError::Checksum`] if a data record's
/// bytes do not match its `sum16`.
#[must_use = "the flash image is the only result of this call"]
pub fn build_flash(rom: &[u8]) -> Result<Vec<u8>, PkgError> {
    const FILE: &str = ROM_LABEL;
    let records = parse_syrb(rom)?;

    let mut top: u64 = 0;
    for record in &records {
        if record.load_addr < FLASH_BASE {
            return Err(PkgError::Corrupt {
                file: FILE,
                reason: "load address below flash base",
            });
        }
        let end = u64::from(record.load_addr) + u64::from(record.size);
        top = top.max(end);
    }
    let size = usize::try_from(top - u64::from(FLASH_BASE))
        .map_err(|_| PkgError::Corrupt { file: FILE, reason: "flash image too large" })?;

    let mut flash = vec![0xFF_u8; size];
    for (index, record) in records.iter().enumerate() {
        if record.flags != 0 {
            continue;
        }
        let start = record.file_offset as usize;
        let data = &rom[start..start + record.size as usize];
        let actual = checksum16(data);
        if actual != record.sum16 {
            return Err(PkgError::Checksum { index, expected: record.sum16, actual });
        }
        let dst = (record.load_addr - FLASH_BASE) as usize;
        flash[dst..dst + data.len()].copy_from_slice(data);
    }
    Ok(flash)
}

/// Decompresses a disk container (`SYSA1` or `MI004`).
///
/// # Errors
///
/// Returns [`PkgError::Truncated`] if the header or zlib stream is cut short,
/// [`PkgError::BadMagic`] if the magic bytes are unknown,
/// [`PkgError::Corrupt`] if `compressed_len > uncompressed_len`,
/// [`PkgError::Inflate`] if the zlib stream is invalid, and
/// [`PkgError::SizeMismatch`] if the output length differs from the header.
#[must_use = "the disk image is the only result of this call"]
pub fn inflate_sysa(image: &[u8]) -> Result<Vec<u8>, PkgError> {
    const FILE: &str = DISK_LABEL;
    if image.len() < SYSA_HEADER_LEN {
        return Err(PkgError::Truncated { file: FILE });
    }
    if image[0..4] != [0x00, 0x00, 0x00, 0x10] || detect_disk_model(image).is_none() {
        return Err(PkgError::BadMagic { file: FILE });
    }
    let uncompressed_len = be_u32(&image[20..24]) as usize;
    let compressed_len = be_u32(&image[24..28]) as usize;
    if compressed_len > image.len() - SYSA_HEADER_LEN {
        return Err(PkgError::Truncated { file: FILE });
    }
    if compressed_len > uncompressed_len {
        return Err(PkgError::Corrupt {
            file: FILE,
            reason: "compressed length exceeds uncompressed length",
        });
    }

    let stream = &image[SYSA_HEADER_LEN..SYSA_HEADER_LEN + compressed_len];
    let mut out = Vec::with_capacity(uncompressed_len.min(1 << 26));
    // Bound the output so a corrupt stream cannot expand without limit.
    ZlibDecoder::new(stream)
        .take(uncompressed_len as u64 + 1)
        .read_to_end(&mut out)
        .map_err(PkgError::Inflate)?;
    if out.len() != uncompressed_len {
        return Err(PkgError::SizeMismatch { expected: uncompressed_len, actual: out.len() });
    }
    Ok(out)
}

/// Builds a [`Package`] from the raw bytes of both package files.
///
/// The model is read from the magic of each file, and both must agree.
///
/// # Errors
///
/// Returns [`PkgError::BadMagic`] for unknown magic, [`PkgError::ModelMismatch`]
/// if the two files belong to different models, and any error from
/// [`build_flash`] or [`inflate_sysa`].
#[must_use = "the package is the only result of this call"]
pub fn from_parts(rom: &[u8], disk_image: &[u8]) -> Result<Package, PkgError> {
    let rom_model = detect_rom_model(rom).ok_or(PkgError::BadMagic { file: ROM_LABEL })?;
    let disk_model = detect_disk_model(disk_image).ok_or(PkgError::BadMagic { file: DISK_LABEL })?;
    if rom_model != disk_model {
        return Err(PkgError::ModelMismatch { rom: rom_model, disk: disk_model });
    }

    let flash = build_flash(rom)?;
    let os_version = read_os_version(&flash);
    let disk = inflate_sysa(disk_image)?;

    let rom_sha = sha256_hex(rom);
    let disk_sha = sha256_hex(disk_image);
    let known_build = KNOWN_BUILDS
        .iter()
        .find(|build| {
            build.model == rom_model && build.rom_sha256 == rom_sha && build.disk_sha256 == disk_sha
        })
        .map(|build| build.label);

    Ok(Package { model: rom_model, flash, disk, os_version, known_build })
}

/// Loads a package from the official `.zip` or from a directory.
///
/// A file path is read as a zip archive. A directory is walked recursively.
/// Members are matched case-insensitively on their last path component
/// against the file names of both models. Entries under `__MACOSX/` and names
/// starting with `._` are skipped. If one model has both of its files, that
/// model is used; if both models have complete sets, the load fails.
///
/// # Errors
///
/// Returns [`PkgError::MissingMember`] if no model has both files,
/// [`PkgError::AmbiguousPackage`] if both models do, plus any error from
/// reading the package or from [`from_parts`].
pub fn load(path: impl AsRef<Path>) -> Result<Package, PkgError> {
    let path = path.as_ref();
    let (rom, disk) = if path.is_dir() {
        load_dir(path)?
    } else {
        load_zip(path)?
    };
    from_parts(&rom, &disk)
}

/// The first match per `(model, kind)` pair, indexed by [`model_index`] and [`kind_index`].
type Slots<T> = [[Option<T>; 2]; 2];

/// The selected model and its flash and disk members.
type Selected<T> = (Model, T, T);

/// Which of a model's two container files a member is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Rom,
    Disk,
}

/// Index of a model within [`MODELS`].
const fn model_index(model: Model) -> usize {
    match model {
        Model::VSynth => 0,
        Model::VSynthXt => 1,
    }
}

/// Index of a member kind within a model's pair of slots.
const fn kind_index(kind: Kind) -> usize {
    match kind {
        Kind::Rom => 0,
        Kind::Disk => 1,
    }
}

/// Matches a member's last path component against both models' file names.
fn classify(name: &str) -> Option<(Model, Kind)> {
    MODELS.into_iter().find_map(|model| {
        if name.eq_ignore_ascii_case(model.rom_name()) {
            Some((model, Kind::Rom))
        } else if name.eq_ignore_ascii_case(model.disk_name()) {
            Some((model, Kind::Disk))
        } else {
            None
        }
    })
}

/// Picks the single model whose flash and disk members are both present.
fn select<T>(slots: Slots<T>) -> Result<Selected<T>, PkgError> {
    let has_rom = slots.iter().any(|pair| pair[kind_index(Kind::Rom)].is_some());
    let mut complete: Vec<Selected<T>> = MODELS
        .into_iter()
        .zip(slots)
        .filter_map(|(model, [rom, disk])| Some((model, rom?, disk?)))
        .collect();
    match complete.len() {
        0 => Err(PkgError::MissingMember(if has_rom { DISK_LABEL } else { ROM_LABEL })),
        1 => Ok(complete.remove(0)),
        _ => Err(PkgError::AmbiguousPackage),
    }
}

fn load_zip(path: &Path) -> Result<(Vec<u8>, Vec<u8>), PkgError> {
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(path)?))?;
    let mut slots: Slots<Vec<u8>> = Default::default();
    for index in 0..archive.len() {
        let mut member = archive.by_index(index)?;
        if member.is_dir() || member.name().starts_with("__MACOSX/") {
            continue;
        }
        let name = file_name(member.name());
        if name.starts_with("._") {
            continue;
        }
        let Some((model, kind)) = classify(name) else {
            continue;
        };
        let slot = &mut slots[model_index(model)][kind_index(kind)];
        if slot.is_none() {
            let mut bytes = Vec::with_capacity(member.size() as usize);
            member.read_to_end(&mut bytes)?;
            *slot = Some(bytes);
        }
    }
    let (_, rom, disk) = select(slots)?;
    Ok((rom, disk))
}

fn load_dir(dir: &Path) -> Result<(Vec<u8>, Vec<u8>), PkgError> {
    let mut slots: Slots<PathBuf> = Default::default();
    find_members(dir, &mut slots)?;
    let (_, rom, disk) = select(slots)?;
    Ok((fs::read(rom)?, fs::read(disk)?))
}

/// Recursively looks for member files, keeping the first match in sorted
/// order for each `(model, kind)` pair.
fn find_members(dir: &Path, slots: &mut Slots<PathBuf>) -> Result<(), PkgError> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::path);
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("._") {
            continue;
        }
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            find_members(&path, slots)?;
        } else if file_type.is_file()
            && let Some((model, kind)) = classify(&name)
        {
            let slot = &mut slots[model_index(model)][kind_index(kind)];
            if slot.is_none() {
                *slot = Some(path);
            }
        }
    }
    Ok(())
}

/// Returns the last `/`- or `\`-separated component of a member name.
fn file_name(member: &str) -> &str {
    member.rsplit(['/', '\\']).next().unwrap_or(member)
}

/// Reads the OS version from the main OS block, if its magic is present.
///
/// Accepts the flash magic of either model at offset 4 of the block.
fn read_os_version(flash: &[u8]) -> Option<String> {
    let magic_at = OS_BLOCK_OFFSET + 4;
    let version_at = OS_BLOCK_OFFSET + 14;
    let magic = flash.get(magic_at..magic_at + 8)?;
    if !MODELS.iter().any(|model| model.rom_magic().as_slice() == magic) {
        return None;
    }
    let version = flash.get(version_at..version_at + 4)?;
    if version.iter().all(|b| (0x20..=0x7E).contains(b)) {
        Some(String::from_utf8_lossy(version).into_owned())
    } else {
        None
    }
}

fn checksum16(data: &[u8]) -> u16 {
    let sum = data.iter().fold(0_u32, |acc, &b| acc.wrapping_add(u32::from(b)));
    (sum & 0xFFFF) as u16
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn be_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    /// Builds a flash container from `(load_addr, flags, sum16 override, data, size)` entries.
    /// Data records are appended after the table; erased records have no data.
    type Entry<'a> = (u32, u16, Option<u16>, &'a [u8], u32);

    fn make_rom(entries: &[Entry<'_>]) -> Vec<u8> {
        let table_end = SYRB_TABLE_START + entries.len() * SYRB_RECORD_LEN;
        let mut rom = b"SYRB1   ".to_vec();
        rom.extend_from_slice(&[0_u8; 8]);
        let mut data = Vec::new();
        let mut table = Vec::new();
        for &(load, flags, sum_override, bytes, size) in entries {
            let file_offset = if flags == 0 { (table_end + data.len()) as u32 } else { 0 };
            if flags == 0 {
                data.extend_from_slice(bytes);
            }
            let sum = sum_override.unwrap_or_else(|| checksum16(bytes));
            table.extend_from_slice(&load.to_be_bytes());
            table.extend_from_slice(&size.to_be_bytes());
            table.extend_from_slice(&sum.to_be_bytes());
            table.extend_from_slice(&flags.to_be_bytes());
            table.extend_from_slice(&file_offset.to_be_bytes());
        }
        rom.extend_from_slice(&table);
        rom.extend_from_slice(&data);
        rom
    }

    fn sample_rom() -> Vec<u8> {
        make_rom(&[
            (0xA000_0010, 0, None, &[1, 2, 3, 4], 4),
            (0xA000_0100, 0, None, &[0x10, 0x20, 0x30], 3),
            (0xA000_0200, 0x0100, None, &[], 0x20),
        ])
    }

    /// Sets the flash magic of a synthetic container to `model`'s.
    fn retag_rom(rom: &mut [u8], model: Model) {
        rom[..8].copy_from_slice(model.rom_magic());
    }

    /// Sets the disk magic (offset 4) of a synthetic container to `model`'s.
    fn retag_disk(image: &mut [u8], model: Model) {
        image[4..12].copy_from_slice(model.disk_magic());
    }

    fn make_sysa(data: &[u8]) -> Vec<u8> {
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        let compressed = enc.finish().unwrap();
        let mut image = vec![0x00, 0x00, 0x00, 0x10];
        image.extend_from_slice(b"SYSA1   ");
        image.extend_from_slice(&[0_u8; 8]);
        image.extend_from_slice(&(data.len() as u32).to_be_bytes());
        image.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
        image.extend_from_slice(&compressed);
        image
    }

    /// Creates a unique scratch directory under the system temp directory.
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vsynth-pkg-test-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_zip(path: &Path, members: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in members {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn parse_syrb_reads_table_until_first_data_record() {
        let records = parse_syrb(&sample_rom()).unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].load_addr, 0xA000_0010);
        assert_eq!(records[0].file_offset, 64);
        assert_eq!(records[2].flags, 0x0100);
    }

    #[test]
    fn build_flash_places_data_and_fills_erased_with_ff() {
        let flash = build_flash(&sample_rom()).unwrap();
        assert_eq!(flash.len(), 0x220);
        assert_eq!(&flash[0x10..0x14], &[1, 2, 3, 4]);
        assert_eq!(&flash[0x100..0x103], &[0x10, 0x20, 0x30]);
        assert!(flash[0..0x10].iter().all(|&b| b == 0xFF));
        assert!(flash[0x200..0x220].iter().all(|&b| b == 0xFF));
        assert_eq!(flash[0x14], 0xFF);
    }

    #[test]
    fn build_flash_rejects_wrong_checksum() {
        let rom = make_rom(&[(0xA000_0000, 0, Some(0x1234), &[1, 2, 3], 3)]);
        match build_flash(&rom) {
            Err(PkgError::Checksum { index: 0, expected: 0x1234, actual }) => {
                assert_eq!(actual, 6);
            }
            other => panic!("expected checksum error, got {other:?}"),
        }
    }

    #[test]
    fn parse_syrb_rejects_bad_magic() {
        let mut rom = sample_rom();
        rom[0] = b'X';
        assert!(matches!(parse_syrb(&rom), Err(PkgError::BadMagic { .. })));
    }

    #[test]
    fn detect_rom_model_recognises_both_models() {
        let mut rom = sample_rom();
        assert_eq!(detect_rom_model(&rom), Some(Model::VSynth));
        retag_rom(&mut rom, Model::VSynthXt);
        assert_eq!(detect_rom_model(&rom), Some(Model::VSynthXt));
        rom[0] = b'X';
        assert_eq!(detect_rom_model(&rom), None);
        assert_eq!(detect_rom_model(&rom[..4]), None);
    }

    #[test]
    fn parse_and_build_accept_xt_magic() {
        let mut rom = sample_rom();
        retag_rom(&mut rom, Model::VSynthXt);
        assert_eq!(parse_syrb(&rom).unwrap().len(), 3);
        let flash = build_flash(&rom).unwrap();
        assert_eq!(&flash[0x10..0x14], &[1, 2, 3, 4]);
    }

    #[test]
    fn inflate_sysa_round_trips() {
        let data: Vec<u8> = (0..5000_u32).map(|i| (i % 251) as u8).collect();
        let image = make_sysa(&data);
        assert_eq!(inflate_sysa(&image).unwrap(), data);
    }

    #[test]
    fn inflate_sysa_accepts_xt_magic() {
        let data = vec![0x42_u8; 300];
        let mut image = make_sysa(&data);
        retag_disk(&mut image, Model::VSynthXt);
        assert_eq!(inflate_sysa(&image).unwrap(), data);
    }

    #[test]
    fn inflate_sysa_rejects_bad_magic() {
        let mut image = make_sysa(b"hello world");
        image[4] = b'Z';
        assert!(matches!(inflate_sysa(&image), Err(PkgError::BadMagic { .. })));
    }

    #[test]
    fn inflate_sysa_rejects_wrong_length() {
        let data = vec![b'h'; 4096];
        let mut image = make_sysa(&data);
        image[20..24].copy_from_slice(&4097_u32.to_be_bytes());
        assert!(matches!(
            inflate_sysa(&image),
            Err(PkgError::SizeMismatch { expected: 4097, actual: 4096 })
        ));
    }

    #[test]
    fn inflate_sysa_rejects_truncated_stream() {
        let mut image = make_sysa(b"hello world");
        image.truncate(image.len() - 1);
        assert!(matches!(inflate_sysa(&image), Err(PkgError::Truncated { .. })));
    }

    #[test]
    fn from_parts_identifies_model_from_magic() {
        let rom = sample_rom();
        let disk = make_sysa(&[9_u8; 64]);
        let vsynth = from_parts(&rom, &disk).unwrap();
        assert_eq!(vsynth.model, Model::VSynth);
        assert_eq!(vsynth.disk, vec![9_u8; 64]);

        let mut xt_rom = rom;
        retag_rom(&mut xt_rom, Model::VSynthXt);
        let mut xt_disk = disk;
        retag_disk(&mut xt_disk, Model::VSynthXt);
        let xt = from_parts(&xt_rom, &xt_disk).unwrap();
        assert_eq!(xt.model, Model::VSynthXt);
        assert_eq!(xt.flash.len(), 0x220);
        assert_eq!(xt.disk, vec![9_u8; 64]);
        assert_eq!(xt.known_build, None);
    }

    #[test]
    fn from_parts_rejects_model_mismatch() {
        let rom = sample_rom();
        let mut disk = make_sysa(&[1_u8; 16]);
        retag_disk(&mut disk, Model::VSynthXt);
        assert!(matches!(
            from_parts(&rom, &disk),
            Err(PkgError::ModelMismatch { rom: Model::VSynth, disk: Model::VSynthXt })
        ));
    }

    #[test]
    fn known_builds_have_valid_digests() {
        assert_eq!(KNOWN_BUILDS.len(), 2);
        for build in KNOWN_BUILDS {
            for digest in [build.rom_sha256, build.disk_sha256] {
                assert_eq!(digest.len(), 64, "{}", build.label);
                assert!(digest.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
            }
        }
    }

    #[test]
    fn load_reads_zip_with_nested_members_and_junk() {
        let dir = scratch("zip");
        let zip_path = dir.join("package.zip");
        let rom = sample_rom();
        let disk = make_sysa(&[7_u8; 100]);
        write_zip(
            &zip_path,
            &[
                ("drivers/readme.pdf", b"%PDF junk"),
                ("__MACOSX/Update/._V-Synth.rom", b"junk"),
                ("Update/V-Synth.rom", &rom),
                ("Update/v-synthdiskimage.BIN", &disk),
            ],
        );
        let package = load(&zip_path).unwrap();
        assert_eq!(package.model, Model::VSynth);
        assert_eq!(package.flash.len(), 0x220);
        assert_eq!(package.disk, vec![7_u8; 100]);
        assert_eq!(package.known_build, None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_selects_xt_package_from_zip() {
        let dir = scratch("xt-zip");
        let zip_path = dir.join("xt.zip");
        let mut rom = sample_rom();
        retag_rom(&mut rom, Model::VSynthXt);
        let mut disk = make_sysa(&[5_u8; 80]);
        retag_disk(&mut disk, Model::VSynthXt);
        write_zip(
            &zip_path,
            &[
                ("VSYNTHXT/Update Files/V-SynthXT.rom", &rom),
                ("VSYNTHXT/Update Files/V-SynthXTDiskImage.bin", &disk),
                ("VSYNTHXT/Update Files/MI004.BIN", b"updater"),
            ],
        );
        let package = load(&zip_path).unwrap();
        assert_eq!(package.model, Model::VSynthXt);
        assert_eq!(package.disk, vec![5_u8; 80]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_rejects_zip_with_both_models_complete() {
        let dir = scratch("ambiguous");
        let zip_path = dir.join("both.zip");
        let rom = sample_rom();
        let disk = make_sysa(&[1_u8; 16]);
        let mut xt_rom = rom.clone();
        retag_rom(&mut xt_rom, Model::VSynthXt);
        let mut xt_disk = disk.clone();
        retag_disk(&mut xt_disk, Model::VSynthXt);
        write_zip(
            &zip_path,
            &[
                ("V-Synth.rom", &rom),
                ("V-SynthDiskImage.bin", &disk),
                ("V-SynthXT.rom", &xt_rom),
                ("V-SynthXTDiskImage.bin", &xt_disk),
            ],
        );
        assert!(matches!(load(&zip_path), Err(PkgError::AmbiguousPackage)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_reads_directory_recursively() {
        let dir = scratch("dir");
        let nested = dir.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("V-Synth.rom"), sample_rom()).unwrap();
        fs::write(nested.join("._V-Synth.rom"), b"garbage").unwrap();
        fs::write(nested.join("V-SynthDiskImage.bin"), make_sysa(&[b'd'; 4096])).unwrap();
        let package = load(&dir).unwrap();
        assert_eq!(package.disk, vec![b'd'; 4096]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_dir_picks_the_model_with_both_files() {
        let dir = scratch("dir-pick");
        // A lone V-Synth flash must not block a complete XT set.
        fs::write(dir.join("V-Synth.rom"), sample_rom()).unwrap();
        let mut xt_rom = sample_rom();
        retag_rom(&mut xt_rom, Model::VSynthXt);
        let mut xt_disk = make_sysa(&[3_u8; 32]);
        retag_disk(&mut xt_disk, Model::VSynthXt);
        fs::write(dir.join("V-SynthXT.rom"), xt_rom).unwrap();
        fs::write(dir.join("V-SynthXTDiskImage.bin"), xt_disk).unwrap();
        let package = load(&dir).unwrap();
        assert_eq!(package.model, Model::VSynthXt);
        assert_eq!(package.disk, vec![3_u8; 32]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_reports_missing_member() {
        let dir = scratch("missing");
        fs::write(dir.join("V-Synth.rom"), sample_rom()).unwrap();
        assert!(matches!(
            load(&dir),
            Err(PkgError::MissingMember(DISK_LABEL))
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn os_version_is_read_from_os_block() {
        let mut flash = vec![0xFF_u8; OS_BLOCK_OFFSET + 32];
        flash[OS_BLOCK_OFFSET + 4..OS_BLOCK_OFFSET + 12].copy_from_slice(b"SYRB1   ");
        flash[OS_BLOCK_OFFSET + 14..OS_BLOCK_OFFSET + 18].copy_from_slice(b"2.00");
        assert_eq!(read_os_version(&flash).as_deref(), Some("2.00"));
        flash[OS_BLOCK_OFFSET + 14] = 0x01;
        assert_eq!(read_os_version(&flash), None);
    }

    #[test]
    fn os_version_accepts_xt_block_magic() {
        let mut flash = vec![0xFF_u8; OS_BLOCK_OFFSET + 32];
        flash[OS_BLOCK_OFFSET + 4..OS_BLOCK_OFFSET + 12].copy_from_slice(b"MI004   ");
        flash[OS_BLOCK_OFFSET + 14..OS_BLOCK_OFFSET + 18].copy_from_slice(b"2.02");
        assert_eq!(read_os_version(&flash).as_deref(), Some("2.02"));
        flash[OS_BLOCK_OFFSET + 4..OS_BLOCK_OFFSET + 12].copy_from_slice(b"XXXX    ");
        assert_eq!(read_os_version(&flash), None);
    }
}
