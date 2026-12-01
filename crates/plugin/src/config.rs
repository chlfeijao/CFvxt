//! Where the plugin finds the user's package and where it keeps its cache.
//!
//! Order for the package path: the persisted plugin state, then the `VXT_PACKAGE` environment
//! variable, then the config file `config.txt` in the application support folder, which holds a
//! line `package = /path/to/VSYNTHXTv202.zip`.

use std::fs;
use std::path::{Path, PathBuf};

/// Folder name under the platform's application support directory.
const APP_DIR: &str = "VXT Emulator";
/// Environment variable that names the package.
pub const PACKAGE_ENV: &str = "VXT_PACKAGE";

/// Application support folder: `~/Library/Application Support/VXT Emulator` on macOS,
/// `%APPDATA%\VXT Emulator` on Windows, `$XDG_DATA_HOME` or `~/.local/share` elsewhere.
#[must_use]
pub fn app_support_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support").join(APP_DIR))
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(APP_DIR))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|d| d.join(APP_DIR))
    }
}

/// Boot snapshots live here.
#[must_use]
pub fn cache_dir() -> Option<PathBuf> {
    app_support_dir().map(|d| d.join("cache"))
}

/// The package path from the first source that names one: `persisted`, then the environment,
/// then the config file.
#[must_use]
pub fn resolve_package(persisted: &str) -> Option<PathBuf> {
    let persisted = persisted.trim();
    if !persisted.is_empty() {
        return Some(PathBuf::from(persisted));
    }
    if let Some(env) = std::env::var_os(PACKAGE_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(env));
    }
    app_support_dir().and_then(|d| read_config_package(&d.join("config.txt")))
}

/// Parse `package = <path>` from a config file. `#` starts a comment; other lines are ignored.
#[must_use]
pub fn read_config_package(path: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(path).ok()?;
    parse_config_package(&text)
}

fn parse_config_package(text: &str) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let line = line.split('#').next()?.trim();
        let (key, value) = line.split_once('=')?;
        (key.trim() == "package" && !value.trim().is_empty()).then(|| PathBuf::from(value.trim()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_line_is_parsed_with_comments() {
        let text = "# my package\npackage = /Users/me/VSYNTHXTv202.zip  # the XT one\n";
        assert_eq!(parse_config_package(text), Some(PathBuf::from("/Users/me/VSYNTHXTv202.zip")));
    }

    #[test]
    fn empty_or_missing_package_is_none() {
        assert_eq!(parse_config_package("package =\n"), None);
        assert_eq!(parse_config_package("other = 1\n"), None);
    }

    #[test]
    fn persisted_path_wins() {
        assert_eq!(resolve_package("  /tmp/a.zip "), Some(PathBuf::from("/tmp/a.zip")));
    }
}
