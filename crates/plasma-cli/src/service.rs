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

pub fn plist(exe: &str, home: &str, path: &str, log: &str, xdg: &[(&str, &str)]) -> String {
    let (exe, home, path, log) = (xml(exe), xml(home), xml(path), xml(log));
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
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key><array><string>{exe}</string><string>serve</string></array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n  <key>ProcessType</key><string>Background</string>\n  <key>StandardOutPath</key><string>{log}</string>\n  <key>StandardErrorPath</key><string>{log}</string>\n  <key>EnvironmentVariables</key>\n  <dict>\n    <key>HOME</key><string>{home}</string>\n    <key>PATH</key><string>{path}</string>\n{xdg}  </dict>\n</dict>\n</plist>\n"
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
        "[Unit]\nDescription=plasma server (stems and sessions)\n\n[Service]\nExecStart={} serve\nRestart=always\nRestartSec=3\nEnvironment={}\nEnvironment={}\n{xdg}\n[Install]\nWantedBy=default.target\n",
        quoted(exe),
        quoted(&format!("HOME={home}")),
        quoted(&format!("PATH={path}")),
    )
}

struct Ctx {
    exe: String,
    home: PathBuf,
    path: String,
    log: PathBuf,
    xdg: Vec<(&'static str, String)>,
}

impl Ctx {
    fn get() -> Result<Self, String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("set HOME")?;
        let data = plasma_store::default_dir().ok_or("set HOME or XDG_DATA_HOME")?;
        Ok(Self {
            exe: std::env::current_exe()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned(),
            path: std::env::var("PATH").unwrap_or_default(),
            log: data.join("log/service.log"),
            xdg: ["XDG_CONFIG_HOME", "XDG_DATA_HOME"]
                .into_iter()
                .map(|key| {
                    let default = if key == "XDG_CONFIG_HOME" {
                        ".config"
                    } else {
                        ".local/share"
                    };
                    let value = std::env::var_os(key)
                        .filter(|value| !value.is_empty())
                        .map_or_else(|| home.join(default), PathBuf::from);
                    let value = if value.is_absolute() {
                        value
                    } else {
                        std::env::current_dir()
                            .unwrap_or_else(|_| home.clone())
                            .join(value)
                    };
                    (key, value.to_string_lossy().into_owned())
                })
                .collect(),
            home,
        })
    }

    fn plist_path(&self) -> PathBuf {
        self.home
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist"))
    }

    fn unit_path(&self) -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map_or_else(|| self.home.join(".config"), PathBuf::from)
            .join("systemd/user")
            .join(UNIT)
    }

    fn plist_text(&self) -> String {
        plist(
            &self.exe,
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

fn run(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn uid() -> Result<String, String> {
    let o = Command::new("id")
        .arg("-u")
        .output()
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

fn dir_arg(args: &[String]) -> Result<Option<PathBuf>, String> {
    match args {
        [] => Ok(None),
        [f, d] if f == "--dir" => Ok(Some(PathBuf::from(d))),
        _ => Err(USAGE.to_owned()),
    }
}

pub async fn main(args: &[String]) -> Result<u8, String> {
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
    let l = crate::load()?;
    if crate::daemon::read(&l.paths.registration())
        .is_some_and(|r| r.pid.is_some_and(crate::daemon::alive))
    {
        return Err(
            "a plasma server is already running and holds the store; run plasma stop first (it ends the sessions it runs), then plasma service install"
                .into(),
        );
    }
    if let Some(d) = c.log.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    if cfg!(target_os = "macos") {
        let p = c.plist_path();
        write(&p, &c.plist_text())?;
        let domain = format!("gui/{}", uid()?);
        let _ = run("launchctl", &["bootout", &format!("{domain}/{LABEL}")]);
        if !run("launchctl", &["bootstrap", &domain, &p.to_string_lossy()]) {
            return Err(format!("launchctl could not load {}", p.display()));
        }
        println!(
            "installed {}; the server starts now and at every login",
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
        let _ = run(
            "launchctl",
            &["bootout", &format!("gui/{}/{LABEL}", uid()?)],
        );
        let _ = std::fs::remove_file(c.plist_path());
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
        let on = run("launchctl", &["print", &format!("gui/{}/{LABEL}", uid()?)]);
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
    fn the_plist_keeps_the_server_alive_with_the_users_path_and_escapes_xml() {
        let p = plist(
            "/a b/plasma",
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
        assert!(u.contains("ExecStart=\"/a b/plasma\" serve\n"));
        assert!(u.contains("Restart=always\n") && u.contains("WantedBy=default.target\n"));
        assert!(u.contains("Environment=\"PATH=/bin:/100%%\"\n"));
        assert!(u.contains("Environment=\"HOME=/home/u\"\n"));
        assert!(u.contains("Environment=\"XDG_CONFIG_HOME=/a b/config\"\n"));
        assert!(u.contains("Environment=\"XDG_DATA_HOME=/data/100%%\"\n"));
    }
}
