# Platforms

Plasma builds and runs on Linux, macOS and Windows (x86_64-pc-windows-msvc). Termux on Android is covered in [termux](termux.md). Every difference lives behind `cfg` gates and safe `std` APIs; the workspace forbids `unsafe`.

| | Linux | macOS | Windows |
|---|---|---|---|
| Shell tool | `sh -c` | `sh -c` | `pwsh`, else `powershell`, else `cmd` |
| Detached server | `setsid` in `plasma serve --detached` | same | spawned with `DETACHED_PROCESS \| CREATE_NEW_PROCESS_GROUP \| CREATE_NO_WINDOW` |
| `plasma stop` | `SIGTERM`, then `--force` sends `SIGKILL` | same | `taskkill /PID <pid> /T /F` in both modes |
| Background shell tasks | process group killed with `SIGKILL` | same | `taskkill /T /F` on the shell and its children |
| Managed service | systemd user unit | launchd daemon | none |
| Data dir | `$XDG_DATA_HOME/plasma`, else `~/.local/share/plasma` | same | `$XDG_DATA_HOME/plasma`, else `%LOCALAPPDATA%\plasma` |
| Cells dir | `$XDG_CONFIG_HOME/plasma/cells`, else `~/.config/plasma/cells` | same | `$XDG_CONFIG_HOME\plasma\cells`, else `%APPDATA%\plasma\cells` |
| `~/.plasma` layer | `$HOME/.plasma` | same | `%USERPROFILE%\.plasma` (`$HOME` wins when set) |
| File modes | secrets 0600, dirs 0700 | same | not applied; the user profile's access rules protect them |
| Disk space warning | `statvfs` | `statvfs` | `GetDiskFreeSpaceEx` through `fs4` |
| Memory warning | `MemAvailable` | `vm_stat` | none |
| TUI CPU and RAM readout | yes | yes | `?` (disk only) |
| Install | `install.sh` | `install.sh` | `install.ps1` |

## Linux

The full workspace test suite passes on Linux. To run it from a Mac, `script/linux-test [cargo test args]` builds `plasma-cli` and `plasma-tui` and runs the workspace tests in Docker (`rust:1.93.1`, image from `script/linux.Dockerfile`) as a non-root user, because root bypasses file modes and the permission tests need them. It mounts the worktree at `/src` and keeps the Linux target dir and cargo registry in the named volumes `plasma-linux-target` and `plasma-linux-cargo`. Arguments pass through, so `script/linux-test -p plasma-kernel` runs one crate.

## macOS

Directory walks rooted at or above your home skip `~/Library`, so Plasma does not read other apps' data and macOS does not ask "plasma would like to access data from other apps". `install.sh` signs both binaries with a fixed identifier; run `script/codesign-setup` once for a stable identity so macOS remembers permissions across reinstalls. See [troubleshooting](troubleshooting.md).

## Windows

Windows support is compile- and clippy-checked from macOS with `cargo xwin`; the Windows runtime has not been exercised.

- **Shell.** The shell is found once, on first use, by looking for `pwsh.exe` then `powershell.exe` on `PATH`; `cmd` is the fallback. PowerShell runs `-NoLogo -NoProfile -NonInteractive -Command` with the console output encoding set to UTF-8; `cmd` runs `/D /S /C "<command>"` and writes in the console code page, which may garble non-ASCII output. The `shell` tool's description names the three. Commands do not see your profile, and `cd` and variables do not persist between calls.
- **Shell rules.** Rules on the `shell` tool match each part of a line split at `;`, `&`, `&&`, `||`, `|`, newlines and parentheses. On Windows the scan reads a backtick or `^` as the escape, `\` as a path separator, and folds case and a trailing `.exe`, `.cmd`, `.bat`, `.com` or `.ps1` off the command name, so `C:\Git\GIT.EXE push` matches `git push*`. `pwsh`, `powershell`, `cmd`, `iex`, `Invoke-Expression` and `wsl` are shells whose string argument is scanned too; `-EncodedCommand` is not decoded. Path subjects of the file tools use `/` separators, so a rule written `src/**` matches on every platform.
- **Server.** `plasma` starts the detached `plasma serve` on demand and attaches to it as on Unix; exiting the TUI never stops it. Windows has no signal a console-less process can catch, so `plasma stop` and `plasma stop --force` both end the process tree with `taskkill`; the SQLite store survives a kill and sessions recover at the next start. Before a forced stop, the registered pid's image name must match the registered executable. A server whose registration is gone cannot be found through the store lock, because Windows does not let another handle read a locked file.
- **No managed service.** `plasma service install` reports that services are unsupported on Windows. Stems and other server work run while the server is up.
- **MCP.** A stdio server starts without a console window and is ended with its children. The command is resolved through `PATH` and `PATHEXT`, so `npx` finds `npx.cmd`. A `.cmd` or `.bat` hit runs through `cmd /D /S /C` with each argument quoted; an argument containing `%` or a line break is refused, since `cmd` would expand it.
- **Login.** `plasma login <provider>` reads the key in crossterm raw mode on every platform, so it is not echoed; Ctrl-C, Esc or an error restores the terminal. Piped stdin is read as a line.
- **Limits.** `plasma incident` is unsupported. The `${file:PATH}` check that a secret file is private is skipped.
- **Install.** `install.ps1` builds with `--release` and copies `plasma.exe` and `plasma-tui.exe` into `%LOCALAPPDATA%\plasma\bin` (or `$env:PLASMA_INSTALL_DIR`), printing the `PATH` change to make. `plasma update` runs it from its checkout.
