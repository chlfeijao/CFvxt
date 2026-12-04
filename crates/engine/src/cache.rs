//! Boot snapshot cache: the file name is the package's SHA-256 and the snapshot format version.

use std::fs::File;
use std::fmt::Write as _;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// SHA-256 of a file as lowercase hex, read in streaming fashion.
///
/// # Errors
/// Fails if the file cannot be read (a directory package is not supported: hash its ZIP instead).
pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let mut hex = String::with_capacity(64);
    for b in hasher.finalize() {
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

use crate::CardMode;

/// The snapshot file for a package hash (default V-Synth 2.0): `<cache>/<hash>-v<snapshot version>.snap`.
#[must_use]
pub fn snapshot_path(cache_dir: &Path, hash: &str) -> PathBuf {
    snapshot_path_for(cache_dir, hash, CardMode::VSynth)
}

/// The snapshot file for a package hash and V-Card mode:
/// - `VSynth` -> `<cache>/<hash>-v<version>.snap`
/// - `Vc1`    -> `<cache>/<hash>-vc1-v<version>.snap`
/// - `Vc2`    -> `<cache>/<hash>-vc2-v<version>.snap`
#[must_use]
pub fn snapshot_path_for(cache_dir: &Path, hash: &str, card: CardMode) -> PathBuf {
    match card {
        CardMode::VSynth => cache_dir.join(format!("{hash}-v{}.snap", machine::SNAPSHOT_VERSION)),
        CardMode::Vc1 => cache_dir.join(format!("{hash}-vc1-v{}.snap", machine::SNAPSHOT_VERSION)),
        CardMode::Vc2 => cache_dir.join(format!("{hash}-vc2-v{}.snap", machine::SNAPSHOT_VERSION)),
    }
}
