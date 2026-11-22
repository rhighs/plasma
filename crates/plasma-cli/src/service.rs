use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "usage: plasma service install|uninstall|status";

const LABEL: &str = "to.superaligned.plasma";
const UNIT: &str = "plasma.service";

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn plist(
    exe: &str,
    user: &str,
    home: &str,
    path: &str,
    log: &str,
    xdg: &[(&str, &str)],
) -> String {
    let (exe, user, home, path, log) = (xml(exe), xml(user), xml(home), xml(path), xml(log));
    let xdg: String = xdg
        .iter()
        .map(|(key, value)| {
            format!(
                "    <key>{}</key><string>{}</string>\n",
                xml(key),
                xml(value)
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key><array><string>{exe}</string><string>serve</string><string>--managed</string></array>\n  <key>UserName</key><string>{user}</string>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n  <key>ProcessType</key><string>Background</string>\n  <key>StandardOutPath</key><string>{log}</string>\n  <key>StandardErrorPath</key><string>{log}</string>\n  <key>EnvironmentVariables</key>\n  <dict>\n    <key>HOME</key><string>{home}</string>\n    <key>PATH</key><string>{path}</string>\n{xdg}  </dict>\n</dict>\n</plist>\n"
    )
}

fn quoted(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
    )
}

pub fn unit(exe: &str, home: &str, path: &str, xdg: &[(&str, &str)]) -> String {
    let xdg: String = xdg
        .iter()
        .map(|(key, value)| format!("Environment={}\n", quoted(&format!("{key}={value}"))))
        .collect();
    format!(
        "[Unit]\nDescription=plasma server (stems and sessions)\n\n[Service]\nExecStart={} serve --managed\nRestart=always\nRestartSec=3\nEnvironment={}\nEnvironment={}\n{xdg}\n[Install]\nWantedBy=default.target\n",
        quoted(exe),
        quoted(&format!("HOME={home}")),
        quoted(&format!("PATH={path}")),
    )
}

struct Ctx {
    exe: String,
    user: String,
    home: PathBuf,
    path: String,
    log: PathBuf,
    xdg: Vec<(&'static str, String)>,
}

/// The directory an XDG variable selects: unset or empty means `home/default`,
/// and a relative value is taken from where the service was installed.
fn xdg_dir(var: Option<OsString>, default: &str, home: &Path, cwd: &Path) -> PathBuf {
    let dir = var
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(default), PathBuf::from);
    if dir.is_absolute() {
        dir
    } else {
        cwd.join(dir)
    }
}

impl Ctx {
    fn get() -> Result<Self, String> {
        Self::resolve(|k| std::env::var_os(k), std::env::current_dir().ok())
    }

    fn resolve(
        env: impl Fn(&str) -> Option<OsString>,
        cwd: Option<PathBuf>,
    ) -> Result<Self, String> {
        let home = env("HOME").map(PathBuf::from).ok_or("set HOME")?;
        let cwd = cwd.unwrap_or_else(|| home.clone());
        let config = xdg_dir(env("XDG_CONFIG_HOME"), ".config", &home, &cwd);
        let data = xdg_dir(env("XDG_DATA_HOME"), ".local/share", &home, &cwd);
        let text = |p: &Path| p.to_string_lossy().into_owned();
        Ok(Self {
            exe: text(&std::env::current_exe().map_err(|e| e.to_string())?),
            user: env("USER")
                .map(|u| u.to_string_lossy().into_owned())
                .ok_or("set USER")?,
            path: env("PATH")
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            log: data.join("plasma/log/service.log"),
            xdg: vec![
                ("XDG_CONFIG_HOME", text(&config)),
                ("XDG_DATA_HOME", text(&data)),
            ],
            home,
        })
    }

    fn xdg(&self, key: &str) -> &str {
        self.xdg
            .iter()
            .find_map(|(k, v)| (*k == key).then_some(v.as_str()))
            .unwrap_or_default()
    }

    fn plist_path(&self) -> PathBuf {
        Path::new("/Library/LaunchDaemons").join(format!("{LABEL}.plist"))
    }

    fn unit_path(&self) -> PathBuf {
        Path::new(self.xdg("XDG_CONFIG_HOME"))
            .join("systemd/user")
            .join(UNIT)
    }

    fn plist_text(&self) -> String {
        plist(
            &self.exe,
            &self.user,
            &self.home.to_string_lossy(),
            &self.path,
            &self.log.to_string_lossy(),
            &self
                .xdg
                .iter()
                .map(|(key, value)| (*key, value.as_str()))
                .collect::<Vec<_>>(),
        )
    }

    fn unit_text(&self) -> String {
        unit(
            &self.exe,
            &self.home.to_string_lossy(),
            &self.path,
            &self
                .xdg
                .iter()
                .map(|(key, value)| (*key, value.as_str()))
                .collect::<Vec<_>>(),
        )
    }
}

fn write(p: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))
}

/// launchd opens the log it is given and keeps its mode, so the service log
/// is created private, and an older one is made so.
#[cfg(unix)]
fn private_log(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{}: {e}", p.display()))
}

fn run(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn sudo(args: &[&str]) -> Result<(), String> {
    let ok = Command::new("sudo")
        .args(args)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err(format!("sudo {} failed", args.join(" ")));
    }
    Ok(())
}

fn mac_target() -> String {
    format!("system/{LABEL}")
}

fn mac_loaded() -> Result<bool, String> {
    launchctl_print(&mac_target())
}

fn launchctl_print(target: &str) -> Result<bool, String> {
    launchctl_print_result(
        target,
        Command::new("/bin/launchctl")
            .args(["print", target])
            .output(),
    )
}

fn launchctl_print_result(
    target: &str,
    out: std::io::Result<std::process::Output>,
) -> Result<bool, String> {
    const NO_SUCH_DOMAIN: i32 = 112;
    const NO_SUCH_SERVICE: i32 = 113;

    let out = out.map_err(|err| format!("launchctl print {target}: {err}"))?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(NO_SUCH_SERVICE) => Ok(false),
        Some(NO_SUCH_DOMAIN) if target.starts_with("gui/") => Ok(false),
        _ => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let status = out.status;
            let detail = stderr.trim();
            if detail.is_empty() {
                Err(format!("launchctl print {target} failed ({status})"))
            } else {
                Err(format!(
                    "launchctl print {target} failed ({status}): {detail}"
                ))
            }
        }
    }
}

fn mac_uid() -> Result<u32, String> {
    let out = Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .map_err(|err| format!("id -u: {err}"))?;
    if !out.status.success() {
        return Err(format!("id -u failed: {}", out.status));
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .map_err(|err| format!("id -u returned an invalid UID: {err}"))
}

fn check_legacy_agent(
    home: &Path,
    system_library: &Path,
    uid: u32,
    mut loaded: impl FnMut(&str) -> Result<bool, String>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    let mut steps = Vec::new();
    for domain in ["user", "gui"] {
        let target = format!("{domain}/{uid}/{LABEL}");
        match loaded(&target) {
            Ok(true) => steps.push(format!(
                "unload `{target}` with `launchctl bootout {target}`"
            )),
            Ok(false) => {}
            Err(err) => errors.push(format!("could not check `{target}`: {err}")),
        }
    }
    for dir in [
        home.join("Library/LaunchAgents"),
        system_library.join("LaunchAgents"),
    ] {
        let plist = dir.join(format!("{LABEL}.plist"));
        match std::fs::symlink_metadata(&plist) {
            Ok(_) => steps.push(format!("move `{}` out of LaunchAgents", plist.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => errors.push(format!("could not check {}: {err}", plist.display())),
        }
    }
    if !steps.is_empty() {
        errors.push(format!(
            "a legacy Plasma LaunchAgent is present; when ready to stop the old managed server, {}",
            steps.join("; ")
        ));
    }
    if errors.is_empty() {
        return Ok(());
    }
    Err(format!(
        "launchd migration preflight blocked installation: {}. Resolve the reported issues, then run `plasma service install` again",
        errors.join(". ")
    ))
}

fn unload() -> Result<(), String> {
    if mac_loaded()? {
        sudo(&["launchctl", "bootout", &mac_target()])?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn active_for_store() -> Option<PathBuf> {
    None
}

#[cfg(unix)]
pub fn active_for_store() -> Option<PathBuf> {
    let c = Ctx::get().ok()?;
    let data = c.xdg("XDG_DATA_HOME");
    if cfg!(target_os = "macos") {
        let text = std::fs::read_to_string(c.plist_path()).ok()?;
        (text.contains(&format!(
            "<key>XDG_DATA_HOME</key><string>{}</string>",
            xml(data)
        )) && mac_loaded().ok()?)
        .then_some(c.log)
    } else if cfg!(target_os = "linux") {
        let text = std::fs::read_to_string(c.unit_path()).ok()?;
        (text.lines().any(|line| {
            line == format!("Environment={}", quoted(&format!("XDG_DATA_HOME={data}")))
        }) && run("systemctl", &["--user", "is-active", "--quiet", UNIT]))
        .then_some(c.log)
    } else {
        None
    }
}

fn dir_arg(args: &[String]) -> Result<Option<PathBuf>, String> {
    match args {
        [] => Ok(None),
        [f, d] if f == "--dir" => Ok(Some(PathBuf::from(d))),
        _ => Err(USAGE.to_owned()),
    }
}

pub async fn main(args: &[String]) -> Result<u8, String> {
    if cfg!(windows) {
        return Err(
            "plasma service is not supported on Windows; `plasma` starts a detached server on demand"
                .into(),
        );
    }
    match args.first().map(String::as_str) {
        Some("install") => install(dir_arg(&args[1..])?).await,
        Some("uninstall") => uninstall(dir_arg(&args[1..])?),
        Some("status") if args.len() == 1 => status().await,
        _ => Err(USAGE.to_owned()),
    }
}

async fn install(dir: Option<PathBuf>) -> Result<u8, String> {
    let c = Ctx::get()?;
    if let Some(d) = dir {
        write(&d.join(format!("{LABEL}.plist")), &c.plist_text())?;
        write(&d.join(UNIT), &c.unit_text())?;
        println!("wrote {LABEL}.plist and {UNIT} in {}", d.display());
        return Ok(0);
    }
    if !cfg!(unix) || !(cfg!(target_os = "macos") || cfg!(target_os = "linux")) {
        return Err("plasma service supports macOS (launchd) and Linux (systemd --user)".into());
    }
    if cfg!(target_os = "macos") {
        check_legacy_agent(&c.home, Path::new("/Library"), mac_uid()?, launchctl_print)?;
    }
    if let Some(d) = c.log.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    if cfg!(target_os = "macos") {
        #[cfg(unix)]
        private_log(&c.log)?;
        let p = c.plist_path();
        let text = c.plist_text();
        if mac_loaded()? {
            if std::fs::read_to_string(&p).is_ok_and(|old| old == text) {
                println!("{} is already installed", p.display());
                return Ok(0);
            }
            return Err("the LaunchDaemon is loaded with different settings; run `plasma service uninstall` before installing again (this stops the managed server)".into());
        }
        let tmp = c.log.with_file_name(format!("{LABEL}.plist"));
        write(&tmp, &text)?;
        let (tmp_s, p_s) = (tmp.to_string_lossy(), p.to_string_lossy());
        let copied = sudo(&[
            "install", "-m", "644", "-o", "root", "-g", "wheel", &tmp_s, &p_s,
        ]);
        let _ = std::fs::remove_file(&tmp);
        copied?;
        sudo(&["launchctl", "bootstrap", "system", &p_s])?;
        println!(
            "installed {}; the server starts now and at every boot",
            p.display()
        );
    } else {
        let p = c.unit_path();
        write(&p, &c.unit_text())?;
        if !run("systemctl", &["--user", "daemon-reload"])
            || !run("systemctl", &["--user", "enable", "--now", UNIT])
        {
            return Err(format!("systemctl --user could not start {UNIT}"));
        }
        println!(
            "installed {}; the server starts now and at every login",
            p.display()
        );
    }
    println!("if a server already holds the store, the service takes over when it exits");
    println!("plasma stop restarts it with new settings; plasma service uninstall removes it");
    Ok(0)
}

fn uninstall(dir: Option<PathBuf>) -> Result<u8, String> {
    let c = Ctx::get()?;
    if let Some(d) = dir {
        let _ = std::fs::remove_file(d.join(format!("{LABEL}.plist")));
        let _ = std::fs::remove_file(d.join(UNIT));
        println!("removed the files in {}", d.display());
        return Ok(0);
    }
    if cfg!(target_os = "macos") {
        unload()?;
        let p = c.plist_path();
        if p.exists() {
            sudo(&["rm", "-f", &p.to_string_lossy()])?;
        }
    } else if cfg!(target_os = "linux") {
        let _ = run("systemctl", &["--user", "disable", "--now", UNIT]);
        let _ = std::fs::remove_file(c.unit_path());
        let _ = run("systemctl", &["--user", "daemon-reload"]);
    } else {
        return Err("plasma service supports macOS (launchd) and Linux (systemd --user)".into());
    }
    println!("removed the service; the server it ran is stopped");
    Ok(0)
}

async fn status() -> Result<u8, String> {
    let c = Ctx::get()?;
    let (file, loaded) = if cfg!(target_os = "macos") {
        let f = c.plist_path();
        let on = mac_loaded()?;
        (f, on)
    } else {
        (
            c.unit_path(),
            run("systemctl", &["--user", "is-active", "--quiet", UNIT]),
        )
    };
    println!(
        "service  {}{}",
        if file.exists() {
            "installed"
        } else {
            "not installed"
        },
        if file.exists() {
            if loaded { ", loaded" } else { ", not loaded" }
        } else {
            ""
        }
    );
    let l = crate::load()?;
    println!("server   {}", crate::daemon::status(&l).await);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_launch_agent_preflight_detects_both_plists_and_loaded_domains_independently()
    -> Result<(), String> {
        let targets = [
            "user/501/to.superaligned.plasma",
            "gui/501/to.superaligned.plasma",
        ];
        for mask in 0..4 {
            for loaded in [&[][..], &targets[..1], &targets[1..], &targets[..]] {
                let tmp = tempfile::tempdir().map_err(|err| err.to_string())?;
                let home = tmp.path().join("home");
                let library = tmp.path().join("Library");
                let plists = [
                    home.join("Library/LaunchAgents/to.superaligned.plasma.plist"),
                    library.join("LaunchAgents/to.superaligned.plasma.plist"),
                ];
                for (i, p) in plists.iter().enumerate() {
                    if mask & (1 << i) != 0 {
                        write(p, "legacy plist")?;
                    }
                }

                let mut printed = Vec::new();
                let result = check_legacy_agent(&home, &library, 501, |target| {
                    printed.push(target.to_owned());
                    Ok(loaded.contains(&target))
                });

                assert_eq!(printed, targets);
                for (i, p) in plists.iter().enumerate() {
                    assert_eq!(p.exists(), mask & (1 << i) != 0);
                    if p.exists() {
                        assert_eq!(
                            std::fs::read_to_string(p).map_err(|err| err.to_string())?,
                            "legacy plist"
                        );
                    }
                }
                if mask == 0 && loaded.is_empty() {
                    assert!(result.is_ok());
                    continue;
                }

                let Err(msg) = result else {
                    return Err("legacy agent did not block migration".into());
                };
                for (i, p) in plists.iter().enumerate() {
                    assert_eq!(
                        msg.contains(&format!("move `{}`", p.display())),
                        mask & (1 << i) != 0
                    );
                }
                for target in targets {
                    assert_eq!(
                        msg.contains(&format!("launchctl bootout {target}")),
                        loaded.contains(&target)
                    );
                }
                assert!(msg.contains("plasma service install"));
            }
        }
        Ok(())
    }

    #[test]
    fn legacy_launch_agent_preflight_reports_failed_probe_without_hiding_known_conflicts()
    -> Result<(), String> {
        let tmp = tempfile::tempdir().map_err(|err| err.to_string())?;
        let home = tmp.path().join("home");
        let library = tmp.path().join("Library");
        let result = check_legacy_agent(&home, &library, 501, |target| {
            if target.starts_with("user/") {
                Err("permission denied".into())
            } else {
                Ok(true)
            }
        });
        let Err(msg) = result else {
            return Err("probe failure did not block migration".into());
        };
        assert!(msg.contains("user/501/to.superaligned.plasma"));
        assert!(msg.contains("permission denied"));
        assert!(msg.contains("launchctl bootout gui/501/to.superaligned.plasma"));
        Ok(())
    }

    #[test]
    fn legacy_launch_agent_preflight_blocks_when_a_plist_path_cannot_be_checked()
    -> Result<(), String> {
        let tmp = tempfile::tempdir().map_err(|err| err.to_string())?;
        let home = tmp.path().join("home");
        let library = tmp.path().join("Library");
        write(&library.join("LaunchAgents"), "not a directory")?;

        let Err(err) = check_legacy_agent(&home, &library, 501, |_| Ok(false)) else {
            return Err("unreadable plist path did not block migration".into());
        };
        let plist = library.join("LaunchAgents/to.superaligned.plasma.plist");
        assert!(err.contains(&format!("could not check {}", plist.display())));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn launchctl_print_distinguishes_absence_from_probe_failure() -> Result<(), String> {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        let user = "user/501/to.superaligned.plasma";
        let gui = "gui/501/to.superaligned.plasma";
        let system = "system/to.superaligned.plasma";
        let output = |status| {
            Ok(Output {
                status: ExitStatus::from_raw(status),
                stdout: vec![],
                stderr: b"launchctl diagnostic\n".to_vec(),
            })
        };
        assert!(launchctl_print_result(user, output(0))?);
        for (target, code) in [(user, 113), (system, 113), (gui, 112)] {
            assert!(!launchctl_print_result(target, output(code << 8))?);
        }
        for (target, status) in [
            (user, 1 << 8),
            (user, 125 << 8),
            (gui, 125 << 8),
            (system, 112 << 8),
            (gui, 15),
        ] {
            let Err(msg) = launchctl_print_result(target, output(status)) else {
                return Err(format!(
                    "unexpectedly accepted {target} probe status {status}"
                ));
            };
            assert!(msg.contains("launchctl diagnostic"));
        }
        let err = std::io::Error::new(std::io::ErrorKind::NotFound, "launchctl missing");
        let Err(msg) = launchctl_print_result(user, Err(err)) else {
            return Err("missing launchctl was treated as a successful probe".into());
        };
        assert!(msg.contains("launchctl missing"));
        Ok(())
    }

    #[test]
    fn the_plist_keeps_the_server_alive_with_the_users_path_and_escapes_xml() {
        let p = plist(
            "/a b/plasma",
            "u&v",
            "/Users/u",
            "/bin:/x&y",
            "/l/service.log",
            &[
                ("XDG_CONFIG_HOME", "/a & b/config"),
                ("XDG_DATA_HOME", "/a b/data"),
            ],
        );
        assert!(p.contains("<key>Label</key><string>to.superaligned.plasma</string>"));
        assert!(p.contains("<string>/a b/plasma</string><string>serve</string>"));
        assert!(
            p.contains("<key>KeepAlive</key><true/>") && p.contains("<key>RunAtLoad</key><true/>")
        );
        assert!(p.contains("<key>UserName</key><string>u&amp;v</string>"));
        assert!(!p.contains("LimitLoadToSessionType"));
        assert!(p.contains("<string>--managed</string>"));
        assert!(p.contains("<key>PATH</key><string>/bin:/x&amp;y</string>"));
        assert!(p.contains("<key>HOME</key><string>/Users/u</string>"));
        assert!(p.contains("<key>XDG_CONFIG_HOME</key><string>/a &amp; b/config</string>"));
        assert!(p.contains("<key>XDG_DATA_HOME</key><string>/a b/data</string>"));
        assert!(p.contains("<key>StandardErrorPath</key><string>/l/service.log</string>"));
    }

    #[test]
    fn the_unit_restarts_always_and_quotes_what_systemd_would_expand() {
        let u = unit(
            "/a b/plasma",
            "/home/u",
            "/bin:/100%",
            &[
                ("XDG_CONFIG_HOME", "/a b/config"),
                ("XDG_DATA_HOME", "/data/100%"),
            ],
        );
        assert!(u.contains("ExecStart=\"/a b/plasma\" serve --managed\n"));
        assert!(u.contains("Restart=always\n") && u.contains("WantedBy=default.target\n"));
        assert!(u.contains("Environment=\"PATH=/bin:/100%%\"\n"));
        assert!(u.contains("Environment=\"HOME=/home/u\"\n"));
        assert!(u.contains("Environment=\"XDG_CONFIG_HOME=/a b/config\"\n"));
        assert!(u.contains("Environment=\"XDG_DATA_HOME=/data/100%%\"\n"));
    }

    #[cfg(unix)]
    #[test]
    fn the_service_log_is_private_new_or_old() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mode = |p: &Path| {
            std::fs::metadata(p)
                .map(|m| m.permissions().mode() & 0o777)
                .map_err(|e| e.to_string())
        };
        let fresh = tmp.path().join("fresh.log");
        private_log(&fresh)?;
        assert_eq!(mode(&fresh)?, 0o600);
        let old = tmp.path().join("old.log");
        std::fs::write(&old, "kept").map_err(|e| e.to_string())?;
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644))
            .map_err(|e| e.to_string())?;
        private_log(&old)?;
        assert_eq!(mode(&old)?, 0o600);
        assert_eq!(
            std::fs::read_to_string(&old).map_err(|e| e.to_string())?,
            "kept"
        );
        Ok(())
    }

    #[test]
    fn xdg_dirs_default_to_home_and_resolve_empty_and_relative_values() {
        let (home, cwd) = (Path::new("/home/u"), Path::new("/work/here"));
        let dir = |var: Option<&str>, default| xdg_dir(var.map(OsString::from), default, home, cwd);
        assert_eq!(dir(None, ".config"), Path::new("/home/u/.config"));
        assert_eq!(
            dir(Some(""), ".local/share"),
            Path::new("/home/u/.local/share")
        );
        assert_eq!(dir(Some("rel/x"), ".config"), Path::new("/work/here/rel/x"));
        assert_eq!(dir(Some("/a b/c"), ".config"), Path::new("/a b/c"));
    }

    #[test]
    fn the_service_keeps_the_resolved_xdg_dirs_and_logs_under_the_data_dir() -> Result<(), String> {
        let env = |k: &str| {
            let v = match k {
                "HOME" => "/home/u",
                "USER" => "u",
                "XDG_DATA_HOME" => "data dir",
                "XDG_CONFIG_HOME" => "",
                _ => return None,
            };
            Some(OsString::from(v))
        };
        let c = Ctx::resolve(env, Some(PathBuf::from("/work")))?;
        assert_eq!(c.xdg("XDG_DATA_HOME"), "/work/data dir");
        assert_eq!(c.xdg("XDG_CONFIG_HOME"), "/home/u/.config");
        assert_eq!(c.log, Path::new("/work/data dir/plasma/log/service.log"));
        assert_eq!(
            c.unit_path(),
            Path::new("/home/u/.config/systemd/user/plasma.service")
        );
        let (plist, unit) = (c.plist_text(), c.unit_text());
        assert!(plist.contains("<key>XDG_DATA_HOME</key><string>/work/data dir</string>"));
        assert!(plist.contains("<key>XDG_CONFIG_HOME</key><string>/home/u/.config</string>"));
        assert!(plist.contains(
            "<key>StandardOutPath</key><string>/work/data dir/plasma/log/service.log</string>"
        ));
        assert!(unit.contains("Environment=\"XDG_DATA_HOME=/work/data dir\"\n"));
        assert!(unit.contains("Environment=\"XDG_CONFIG_HOME=/home/u/.config\"\n"));
        Ok(())
    }
}
