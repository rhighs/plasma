use plasma_tui_core::{Setting, Settings};
use serde::{Deserialize, Serialize};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub settings: Settings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StateFile {
    #[serde(default = "version")]
    version: u32,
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
            preferences: Preferences::default(),
        }
    }
}

pub fn path() -> Option<PathBuf> {
    crate::config::data_root("XDG_STATE_HOME", ".local/state")
        .map(|root| root.join("plasma").join("state.toml"))
}

pub fn load_preferences() -> Preferences {
    path().map_or_else(Preferences::default, |path| {
        load_preferences_from(&path).unwrap_or_default()
    })
}

pub fn load_preferences_from(path: &Path) -> Result<Preferences, String> {
    Ok(read_document(path)?.preferences)
}

pub fn save_settings(changed: Setting, settings: &Settings) -> Result<(), String> {
    let path = path().ok_or_else(|| "no state directory is known".to_string())?;
    save_settings_to(&path, changed, settings)
}

pub fn save_settings_to(path: &Path, changed: Setting, settings: &Settings) -> Result<(), String> {
    let mut document = read_document(path).unwrap_or_default();
    let saved = &mut document.preferences.settings;
    match changed {
        Setting::Screen => saved.screen.clone_from(&settings.screen),
        Setting::Thinking => saved.thinking = settings.thinking,
        Setting::Theme => saved.theme.clone_from(&settings.theme),
        Setting::Motion => saved.motion = settings.motion,
        Setting::Tools => saved.tools.clone_from(&settings.tools),
        Setting::SubagentRows => saved.subagent_rows = settings.subagent_rows,
    }
    write_document(path, &document)
}

fn read_document(path: &Path) -> Result<StateFile, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str::<StateFile>(&text)
            .map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(StateFile::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

struct TempGuard<'a> {
    path: &'a Path,
    armed: bool,
}

impl Drop for TempGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(self.path);
        }
    }
}

fn write_document(path: &Path, document: &StateFile) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let temporary = parent.join(format!(".state-{}-{unique}.tmp", std::process::id()));
    let text =
        toml::to_string(document).map_err(|error| format!("could not encode state: {error}"))?;
    let mut guard = TempGuard {
        path: &temporary,
        armed: false,
    };
    let write = |guard: &mut TempGuard<'_>| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        guard.armed = true;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(())
    };
    write(&mut guard)
        .map_err(|error| format!("could not write {}: {error}", temporary.display()))?;
    #[cfg(unix)]
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("could not restrict {}: {error}", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("could not replace {}: {error}", path.display()))?;
    guard.armed = false;
    Ok(())
}
