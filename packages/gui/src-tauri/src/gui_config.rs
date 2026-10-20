use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter};

fn path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("home directory is unknown")?;
    Ok(PathBuf::from(home).join(".config").join("supercode").join("gui.yaml"))
}

#[tauri::command]
pub fn gui_config_read() -> Result<Option<String>, String> {
    match std::fs::read_to_string(path()?) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
pub fn gui_config_write(text: String) -> Result<(), String> {
    let file = path()?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    let tmp = file.with_extension("yaml.tmp");
    std::fs::write(&tmp, text).map_err(|err| err.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|err| err.to_string())
}

pub fn watch(app: AppHandle) {
    std::thread::spawn(move || {
        let Ok(file) = path() else { return };
        let mtime = || std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let mut last: Option<SystemTime> = mtime();
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let cur = mtime();
            if cur != last {
                last = cur;
                let _ = app.emit("gui-config-changed", ());
            }
        }
    });
}
