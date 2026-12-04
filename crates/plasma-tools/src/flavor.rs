use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Sh,
    Pwsh,
    Powershell,
    Cmd,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UTF8: &str = "$OutputEncoding=[System.Text.UTF8Encoding]::new($false);try{[Console]::OutputEncoding=$OutputEncoding}catch{};$global:LASTEXITCODE=0;";
const EXIT_PROPAGATE: &str = "\nif(!$?){if($LASTEXITCODE){exit $LASTEXITCODE};exit 1}";

impl Flavor {
    pub fn program(self) -> &'static str {
        match self {
            Self::Sh => "sh",
            Self::Pwsh => "pwsh",
            Self::Powershell => "powershell",
            Self::Cmd => "cmd",
        }
    }

    pub fn args(self, command: &str) -> Vec<String> {
        match self {
            Self::Sh => vec!["-c".into(), command.into()],
            Self::Pwsh | Self::Powershell => vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                format!("{UTF8} {command}{EXIT_PROPAGATE}"),
            ],
            Self::Cmd => vec![
                "/D".into(),
                "/S".into(),
                "/C".into(),
                format!("\"chcp 65001>nul & {command}\""),
            ],
        }
    }
}

pub fn pick(windows: bool, have: impl Fn(&str) -> bool) -> Flavor {
    if !windows {
        Flavor::Sh
    } else if have("pwsh") {
        Flavor::Pwsh
    } else if have("powershell") {
        Flavor::Powershell
    } else {
        Flavor::Cmd
    }
}

pub fn shell_command(command: &str) -> std::process::Command {
    let flavor = get();
    let mut cmd = std::process::Command::new(flavor.program());
    let args = flavor.args(command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
        match (flavor, args.split_last()) {
            (Flavor::Cmd, Some((last, head))) => cmd.args(head).raw_arg(last),
            _ => cmd.args(&args),
        };
    }
    #[cfg(not(windows))]
    cmd.args(&args);
    cmd
}

fn on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|d| Path::new(&d).join(format!("{name}.exe")).is_file())
}

pub fn get() -> Flavor {
    static FLAVOR: OnceLock<Flavor> = OnceLock::new();
    *FLAVOR.get_or_init(|| pick(cfg!(windows), on_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_always_uses_sh() {
        assert_eq!(pick(false, |_| true), Flavor::Sh);
    }

    #[test]
    fn windows_prefers_pwsh_then_powershell_then_cmd() {
        assert_eq!(pick(true, |_| true), Flavor::Pwsh);
        assert_eq!(pick(true, |n| n == "powershell"), Flavor::Powershell);
        assert_eq!(pick(true, |_| false), Flavor::Cmd);
    }

    #[cfg(windows)]
    #[test]
    fn powershell_returns_the_last_commands_status() -> std::io::Result<()> {
        for flavor in [Flavor::Pwsh, Flavor::Powershell] {
            if !on_path(flavor.program()) {
                continue;
            }
            for (cmd, code) in [
                ("cmd /c exit 7", 7),
                ("cmd /c exit 7; echo recovered", 0),
                ("Write-Error 'failed'", 1),
            ] {
                let output = std::process::Command::new(flavor.program())
                    .args(flavor.args(cmd))
                    .output()?;
                assert_eq!(output.status.code(), Some(code), "{flavor:?}: {cmd}");
            }
        }
        Ok(())
    }

    #[test]
    fn each_shell_gets_its_command_switch() {
        assert_eq!(Flavor::Sh.args("ls"), ["-c", "ls"]);
        let ps = Flavor::Pwsh.args("ls");
        assert_eq!(
            &ps[..4],
            ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]
        );
        assert!(ps[4].contains("try{[Console]::OutputEncoding="));
        assert!(ps[4].contains(" ls\nif(!$?)"));
        let commented = Flavor::Pwsh.args("echo hi # trailing comment");
        assert!(commented[4].contains("# trailing comment\nif(!$?)"));
        assert_eq!(
            Flavor::Cmd.args("dir & echo 1"),
            ["/D", "/S", "/C", "\"chcp 65001>nul & dir & echo 1\""]
        );
    }
}
