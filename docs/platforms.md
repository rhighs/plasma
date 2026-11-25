# Platforms

Plasma runs as one foreground application on Linux, macOS and Windows. See [Termux](termux.md) for Android.

| | Linux and macOS | Windows |
|---|---|---|
| Shell tool | `sh -c` | `pwsh`, then `powershell`, then `cmd` |
| Data directory | `$XDG_DATA_HOME/plasma`, otherwise `~/.local/share/plasma` | `$XDG_DATA_HOME\plasma`, otherwise `%LOCALAPPDATA%\plasma` |
| Cells directory | `$XDG_CONFIG_HOME/plasma/cells`, otherwise `~/.config/plasma/cells` | `$XDG_CONFIG_HOME\plasma\cells`, otherwise `%APPDATA%\plasma\cells` |
| User settings | `$HOME/.plasma` | `%USERPROFILE%\.plasma` (`$HOME` wins when set) |
| Secret permissions | Files `0600`, directories `0700` | User profile access rules |

On Linux and macOS, `./install.sh` builds and links `plasma`. On Windows, run `cargo build --release --locked -p plasma-cli --bin plasma` and put `target\release\plasma.exe` on your `PATH`.

## Linux tests from macOS

`script/linux-test` runs the workspace tests in Docker with a temporary home and a non-root user so tests can check file permissions. It caches the Cargo registry and target directory in Docker volumes. Pass Cargo test arguments to narrow the run, for example `script/linux-test -p plasma-kernel`.

## macOS signing

`install.sh` signs `plasma` with a fixed identifier. For macOS to remember permissions across reinstalls, set up a stable signing identity as described in [troubleshooting](troubleshooting.md#macos-permissions).

## Windows tools

The shell runs without profile scripts. PowerShell emits UTF-8; `cmd` uses the console code page. Working directory and variables do not carry over between calls. MCP stdio commands resolve through `PATH` and `PATHEXT`; `.cmd` and `.bat` commands run through `cmd`.
