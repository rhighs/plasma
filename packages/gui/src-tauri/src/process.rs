use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
#[cfg(not(windows))]
use std::thread;
#[cfg(not(windows))]
use std::time::{Duration, Instant};

use crate::{dirs_home, passwd_identity};

static LOGIN_SHELL_PATH: Mutex<Option<String>> = Mutex::new(None);

/// Resolve a desktop tool from the same PATH the user's terminal receives.
/// GUI launches often inherit only a minimal OS PATH, so this is shared by
/// GitHub, Git, terminal, and external-editor integrations.
pub(crate) fn resolve_gui_binary(name: &str) -> Option<PathBuf> {
    which_in_path(&gui_search_path(), name)
}

pub(crate) fn gui_search_path() -> String {
    gui_search_path_from(login_shell_path(), dirs_home(), std::env::var("PATH").ok())
}

/// Avoid starting a login shell in hot paths. If another operation has already
/// resolved it, keep using that result; otherwise preserve the inherited PATH.
pub(crate) fn cached_gui_search_path() -> String {
    gui_search_path_from(
        LOGIN_SHELL_PATH
            .try_lock()
            .ok()
            .and_then(|path| path.clone())
            .filter(|path| !path.is_empty()),
        dirs_home(),
        std::env::var("PATH").ok(),
    )
}

fn gui_search_path_from(
    login_path: Option<String>,
    home: Option<String>,
    existing: Option<String>,
) -> String {
    let mut parts = Vec::new();
    if let Some(path) = login_path {
        parts.extend(std::env::split_paths(&path));
    }
    if let Some(path) = existing {
        parts.extend(std::env::split_paths(&path));
    }
    if let Some(home) = home {
        let home = PathBuf::from(home);
        parts.extend([
            home.join(".local/bin"),
            home.join(".cargo/bin"),
            home.join(".npm-global/bin"),
            home.join(".bun/bin"),
            home.join("AppData/Roaming/npm"),
            home.join("AppData/Local/Yarn/bin"),
            home.join("scoop/shims"),
        ]);
    }
    parts.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/snap/bin"),
    ]);
    #[cfg(windows)]
    parts.extend([
        PathBuf::from(r"C:\Program Files\Git\cmd"),
        PathBuf::from(r"C:\Program Files\nodejs"),
    ]);
    std::env::join_paths(parts)
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn apply_gui_env(cmd: &mut Command) {
    cmd.env("PATH", gui_search_path());
    crate::hide_window_console(cmd);
    if let Some(identity) = passwd_identity() {
        if std::env::var_os("HOME").is_none() {
            cmd.env("HOME", &identity.home);
        }
        if std::env::var_os("USER").is_none() {
            cmd.env("USER", &identity.user);
            cmd.env("LOGNAME", &identity.user);
        }
        if std::env::var_os("SHELL").is_none() && !identity.shell.is_empty() {
            cmd.env("SHELL", &identity.shell);
        }
    } else if let Some(home) = dirs_home() {
        cmd.env("HOME", &home);
        if std::env::var_os("USERPROFILE").is_none() {
            cmd.env("USERPROFILE", &home);
        }
        if std::env::var_os("USER").is_none() {
            if let Ok(username) = std::env::var("USERNAME") {
                cmd.env("USER", username);
            }
        }
    }
    if std::env::var_os("LANG").is_none() && std::env::var_os("LC_ALL").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
}

fn login_shell_path() -> Option<String> {
    let mut cache = LOGIN_SHELL_PATH.lock().ok()?;
    if cache.is_none() {
        *cache = Some(load_login_shell_path().unwrap_or_default());
    }
    cache.clone().filter(|path| !path.is_empty())
}

#[cfg(windows)]
fn load_login_shell_path() -> Option<String> {
    std::env::var("PATH").ok().filter(|path| !path.is_empty())
}

#[cfg(not(windows))]
fn load_login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| {
        if cfg!(target_os = "macos") {
            "/bin/zsh".into()
        } else {
            "/bin/bash".into()
        }
    });
    let mut cmd = Command::new(shell);
    cmd.args(["-lic", "printenv PATH"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    isolate_process_group(&mut cmd);
    let Ok(child) = cmd.spawn() else {
        return None;
    };
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let Ok(Ok(output)) = rx.recv_timeout(Duration::from_secs(5)) else {
        terminate_tree(pid);
        return None;
    };
    let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!path.is_empty()).then_some(path)
}

fn which_in_path(path: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(std::ffi::OsStr::new(path)).find_map(|directory| {
        (!directory.as_os_str().is_empty())
            .then(|| existing_binary(directory.join(name)))
            .flatten()
    })
}

fn existing_binary(path: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    if path.extension().is_none() {
        for extension in ["exe", "cmd", "bat", "com"] {
            let candidate = path.with_extension(extension);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    is_executable_file(&path).then_some(path)
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        std::fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
            && path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    ["exe", "cmd", "bat", "com"]
                        .iter()
                        .any(|allowed| extension.eq_ignore_ascii_case(allowed))
                })
    }
}

/// Stop a group of desktop-owned terminal processes before application exit.
pub(crate) fn terminate_all(pids: &[u32]) {
    let pids: Vec<u32> = pids.iter().copied().filter(|pid| *pid > 1).collect();
    #[cfg(windows)]
    for pid in pids {
        signal_tree(pid, TreeSignal::Kill);
    }
    #[cfg(not(windows))]
    {
        if pids.is_empty() {
            return;
        }
        for pid in &pids {
            signal_tree(*pid, TreeSignal::Term);
        }
        wait_until_dead(&pids, Instant::now() + Duration::from_millis(300));
        let remaining: Vec<u32> = pids.into_iter().filter(|pid| tree_alive(*pid)).collect();
        for pid in &remaining {
            signal_tree(*pid, TreeSignal::Kill);
        }
        wait_until_dead(&remaining, Instant::now() + Duration::from_millis(150));
    }
}

#[cfg(not(windows))]
fn terminate_tree(pid: u32) {
    if pid == 0 || pid == 1 {
        return;
    }
    signal_tree(pid, TreeSignal::Term);
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        if tree_alive(pid) {
            signal_tree(pid, TreeSignal::Kill);
        }
    });
}

#[cfg(not(windows))]
fn wait_until_dead(pids: &[u32], until: Instant) {
    while Instant::now() < until {
        if pids.iter().all(|pid| !tree_alive(*pid)) {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

enum TreeSignal {
    #[cfg(not(windows))]
    Term,
    Kill,
}

fn signal_tree(pid: u32, signal: TreeSignal) {
    #[cfg(unix)]
    {
        let signal = match signal {
            TreeSignal::Term => libc::SIGTERM,
            TreeSignal::Kill => libc::SIGKILL,
        };
        let pid = pid as i32;
        unsafe {
            libc::kill(-pid, signal);
            libc::kill(pid, signal);
        }
    }
    #[cfg(windows)]
    {
        let _ = signal;
        let mut cmd = Command::new("taskkill");
        crate::hide_window_console(&mut cmd);
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = cmd.status();
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = signal;
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }
}

#[cfg(not(windows))]
fn tree_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let pid = pid as i32;
        unsafe { libc::kill(pid, 0) == 0 || libc::kill(-pid, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

#[cfg(not(windows))]
fn isolate_process_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}
