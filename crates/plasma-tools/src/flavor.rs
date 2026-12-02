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
// Windows PowerShell 5.1 throws IOException on `[Console]::OutputEncoding = ...`
// when spawned with CREATE_NO_WINDOW and redirected stdio; guard it so stderr
// stays clean while still configuring UTF-8 whenever a console handle exists.
const UTF8: &str = "$OutputEncoding=[System.Text.UTF8Encoding]::new($false);try{[Console]::OutputEncoding=$OutputEncoding}catch{};$global:LASTEXITCODE=0;";
const EXIT_PROPAGATE: &str = "\nif($LASTEXITCODE -and $LASTEXITCODE -ne 0){exit $LASTEXITCODE}";

impl Flavor {
    pub fn program(self) -> &'static str {
        match self {
            Self::Sh => "sh",
            Self::Pwsh => "pwsh",
            Self::Powershell => "powershell",
            Self::Cmd => "cmd",
        }
    }

    /// The arguments that make the shell run `command` and exit.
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

/// Windows tries `pwsh`, then `powershell`, then `cmd`; every other platform
/// uses `sh`. `have` says whether a program is on the path.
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

/// A command that runs `command` in the shell of this process, with no
/// console window on Windows.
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

/// The shell of this process, found on first use and kept.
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

    #[test]
    fn each_shell_gets_its_command_switch() {
        assert_eq!(Flavor::Sh.args("ls"), ["-c", "ls"]);
        let ps = Flavor::Pwsh.args("ls");
        assert_eq!(
            &ps[..4],
            ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]
        );
        assert!(ps[4].contains("try{[Console]::OutputEncoding="));
        assert!(ps[4].contains(" ls\nif($LASTEXITCODE"));
        let commented = Flavor::Pwsh.args("echo hi # trailing comment");
        assert!(commented[4].contains("# trailing comment\nif($LASTEXITCODE"));
        assert_eq!(
            Flavor::Cmd.args("dir & echo 1"),
            ["/D", "/S", "/C", "\"chcp 65001>nul & dir & echo 1\""]
        );
    }
}
