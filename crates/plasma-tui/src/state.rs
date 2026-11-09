//! The Rust-owned `state.json`: launch consent and client preferences. The
//! file is always written with mode 0600 and never shares a file with the
//! CLI's `cli.json`.
//!
//! The core decides what an approval means; this module only loads and stores
//! the map, so a replay never depends on the filesystem. `cli.json` stays
//! read-only: anything the client must remember lives here instead.

use plasma_tui_core::{Approvals, Settings};
use serde::{Deserialize, Serialize};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Preferences the client owns. Model history is the TUI's, not the CLI's,
/// because `cli.json` does not carry it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    /// The model last chosen in the picker.
    #[serde(default)]
    pub model: Option<String>,
    /// Recently used model slugs, newest first.
    #[serde(default)]
    pub recent_models: Vec<String>,
    /// What `/settings` and `/theme` changed.
    #[serde(default)]
    pub settings: Settings,
}

/// The on-disk envelope. `version` lets a later unit add fields without
/// guessing what an older file meant.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StateFile {
    #[serde(default = "version")]
    version: u32,
    #[serde(default)]
    approvals: Approvals,
    #[serde(default)]
    preferences: Preferences,
}

fn version() -> u32 {
    1
}

impl Default for StateFile {
    fn default() -> Self {
        Self {
            version: version(),
            approvals: Approvals::default(),
            preferences: Preferences::default(),
        }
    }
}

/// `$XDG_STATE_HOME/plasma/state.json`, else
/// `<home>/.local/state/plasma/state.json`.
pub fn path() -> Option<PathBuf> {
    if let Some(directory) = std::env::var_os("XDG_STATE_HOME") {
        return Some(PathBuf::from(directory).join("plasma").join("state.json"));
    }
    crate::config::home().map(|home| {
        home.join(".local")
            .join("state")
            .join("plasma")
            .join("state.json")
    })
}

/// Read the consent map. A missing or unreadable file yields defaults: a
/// client that cannot read its own state still starts, and asks again.
pub fn load() -> Approvals {
    path().map_or_else(Approvals::default, |path| {
        load_from(&path).unwrap_or_default()
    })
}

pub fn load_from(path: &Path) -> Result<Approvals, String> {
    Ok(read_document(path)?.approvals)
}

/// Read the preferences. A missing file yields defaults.
pub fn load_preferences() -> Preferences {
    path().map_or_else(Preferences::default, |path| {
        load_preferences_from(&path).unwrap_or_default()
    })
}

pub fn load_preferences_from(path: &Path) -> Result<Preferences, String> {
    Ok(read_document(path)?.preferences)
}

/// Write the consent map atomically with mode 0600, preserving preferences.
pub fn save(approvals: &Approvals) -> Result<(), String> {
    let path = path().ok_or_else(|| "no state directory is known".to_string())?;
    save_to(&path, approvals)
}

pub fn save_to(path: &Path, approvals: &Approvals) -> Result<(), String> {
    let mut document = read_document(path).unwrap_or_default();
    document.approvals = approvals.clone();
    write_document(path, &document)
}

/// Write preferences atomically with mode 0600, preserving approvals.
pub fn save_preferences(preferences: &Preferences) -> Result<(), String> {
    let path = path().ok_or_else(|| "no state directory is known".to_string())?;
    save_preferences_to(&path, preferences)
}

pub fn save_preferences_to(path: &Path, preferences: &Preferences) -> Result<(), String> {
    let mut document = read_document(path).unwrap_or_default();
    document.preferences = preferences.clone();
    write_document(path, &document)
}

/// Write the settings, preserving every other preference and the approvals.
pub fn save_settings(settings: &Settings) -> Result<(), String> {
    let path = path().ok_or_else(|| "no state directory is known".to_string())?;
    save_settings_to(&path, settings)
}

pub fn save_settings_to(path: &Path, settings: &Settings) -> Result<(), String> {
    let mut document = read_document(path).unwrap_or_default();
    document.preferences.settings = settings.clone();
    write_document(path, &document)
}

/// Remember the model last picked and keep a short history, newest first.
pub fn save_model(slug: &str) -> Result<(), String> {
    let path = path().ok_or_else(|| "no state directory".to_string())?;
    save_model_to(&path, slug)
}

pub fn save_model_to(path: &Path, slug: &str) -> Result<(), String> {
    let mut document = read_document(path).unwrap_or_default();
    let prefs = &mut document.preferences;
    prefs.model = Some(slug.to_string());
    prefs.recent_models.retain(|m| m != slug);
    prefs.recent_models.insert(0, slug.to_string());
    prefs.recent_models.truncate(10);
    write_document(path, &document)
}

fn read_document(path: &Path) -> Result<StateFile, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<StateFile>(&text)
            .map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(StateFile::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn write_document(path: &Path, document: &StateFile) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    // A fresh name plus `create_new` means the write can never follow a
    // pre-existing symlink at the temporary path.
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let temporary = parent.join(format!(".state-{}-{unique}.tmp", std::process::id()));
    let text = serde_json::to_string_pretty(document)
        .map_err(|error| format!("could not encode state: {error}"))?;
    let write = || -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    };
    write().map_err(|error| format!("could not write {}: {error}", temporary.display()))?;
    // `mode` above only applies when the file is created; enforce it again so
    // a reused temporary can never keep wider permissions. Windows has no mode
    // bits: the profile directory's ACL is the boundary.
    #[cfg(unix)]
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("could not restrict {}: {error}", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("could not replace {}: {error}", path.display()))?;
    Ok(())
}
