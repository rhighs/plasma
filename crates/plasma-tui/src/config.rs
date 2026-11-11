//! Load `[tui]` from `~/.plasma/config.toml` without ever writing it.
//!
//! A missing file, a home directory that cannot be
//! resolved or an unreadable file all still start the client: the unreadable
//! case carries the path so the operator learns which file was skipped.

use plasma_tui_core::CliConfig;
use std::path::{Path, PathBuf};

/// What one load produced.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: CliConfig,
    pub path: PathBuf,
    /// Set when the file exists but could not be read or decoded.
    pub warning: Option<String>,
}

/// Read `PLASMA_CLI_CONFIG_CONTENT` when set, else `~/.plasma/config.toml`.
pub fn load() -> Loaded {
    if let Some(content) = std::env::var_os("PLASMA_CLI_CONFIG_CONTENT") {
        let path = PathBuf::from("<PLASMA_CLI_CONFIG_CONTENT>");
        let text = content.to_string_lossy().to_string();
        return parse(&text, path);
    }
    let Some(path) = path() else {
        return Loaded {
            config: CliConfig::default(),
            path: PathBuf::from("config.toml"),
            warning: None,
        };
    };
    load_from(&path)
}

pub fn path() -> Option<PathBuf> {
    home().map(|home| home.join(".plasma").join("config.toml"))
}

/// `$HOME`, which Windows usually leaves unset in favour of `%USERPROFILE%`; the
/// CLI's `os.homedir()` makes the same choice, so both sides share one data root.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| {
            if cfg!(windows) {
                std::env::var_os("USERPROFILE")
            } else {
                None
            }
        })
        .map(PathBuf::from)
}

/// Read one file. Reading is the whole interface: nothing here opens it for
/// writing, and no code path renames or rewrites it.
pub fn load_from(path: &Path) -> Loaded {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text, path.to_path_buf()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Loaded {
            config: CliConfig::default(),
            path: path.to_path_buf(),
            warning: None,
        },
        Err(error) => Loaded {
            config: CliConfig::default(),
            path: path.to_path_buf(),
            warning: Some(format!("{}: {error}", path.display())),
        },
    }
}

fn parse(text: &str, path: PathBuf) -> Loaded {
    match CliConfig::parse(text) {
        Ok(config) => Loaded {
            config,
            path,
            warning: None,
        },
        Err(error) => Loaded {
            config: CliConfig::default(),
            warning: Some(format!("{}: {error}", path.display())),
            path,
        },
    }
}
