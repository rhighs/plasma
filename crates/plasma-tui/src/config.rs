//! Load the CLI-owned `cli.json` without ever writing it.
//!
//! The CLI is the only writer. A missing file, a home directory that cannot be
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

/// Resolve and read `cli.json` from the environment, then the XDG config root.
pub fn load() -> Loaded {
    if let Some(content) = std::env::var_os("PLASMA_CLI_CONFIG_CONTENT") {
        let path = PathBuf::from("<PLASMA_CLI_CONFIG_CONTENT>");
        let text = content.to_string_lossy().to_string();
        return parse(&text, path);
    }
    let Some(path) = path() else {
        return Loaded {
            config: CliConfig::default(),
            path: PathBuf::from("cli.json"),
            warning: None,
        };
    };
    load_from(&path)
}

/// `$PLASMA_CONFIG_DIR/cli.json`, else `$XDG_CONFIG_HOME/plasma/cli.json`,
/// else `<home>/.config/plasma/cli.json`.
pub fn path() -> Option<PathBuf> {
    let root = std::env::var_os("PLASMA_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(|directory| PathBuf::from(directory).join("plasma"))
        })
        .or_else(|| home().map(|home| home.join(".config").join("plasma")))?;
    Some(root.join("cli.json"))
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
