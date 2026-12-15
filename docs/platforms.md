# Platforms

Plasma runs as a single foreground binary on Linux, macOS, and Windows. For Android, see [Termux](termux.md).

| Aspect | Linux and macOS | Windows |
| --- | --- | --- |
| Shell tool | `sh -c` | `pwsh`, falling back to `powershell`, then `cmd` |
| Data directory | `$XDG_DATA_HOME/plasma` (default `~/.local/share/plasma`) | `$XDG_DATA_HOME\plasma` (default `%LOCALAPPDATA%\plasma`) |
| User config | `$HOME/.plasma` | `%USERPROFILE%\.plasma` (`$HOME` takes priority if set) |
| Secret permissions | Files `0600`, directories `0700` | Windows user profile ACLs |

On Linux and macOS, run `./install.sh` to build and symlink `plasma` into `~/.local/bin`. On Windows, run `.\install.ps1` from a checkout to build `plasma.exe` with Cargo and install it atomically into `%LOCALAPPDATA%\plasma\bin` (or `$env:PLASMA_INSTALL_DIR`; add that folder to your user `PATH` if prompted):

```powershell
.\install.ps1
```

Or build manually and add `target\release` to your `PATH`:

```sh
cargo build --release --locked -p plasma-cli --bin plasma
```

## macOS code signing

`install.sh` signs the installed binary with a consistent identifier. Without a local signing certificate, macOS uses an ad hoc signature and may re-prompt for folder access after every reinstall. See [troubleshooting](troubleshooting.md#macos-permissions) to create a persistent local certificate.

## Windows shell and MCP notes

Shell tool invocations run without loading shell profile scripts. PowerShell emits UTF-8; `cmd` uses the active console code page. Working directory and environment mutations do not persist between separate tool calls. MCP stdio servers resolve executables through `PATH` and `PATHEXT`, invoking `.cmd` and `.bat` wrappers via `cmd`.
