# Supercode GUI

The Supercode desktop client for Windows, macOS, and Linux, built with React and Tauri. [UPSTREAM.md](UPSTREAM.md) records source provenance and local changes. The TUI remains the reference interface.

## Install a release

Download the [Supercode GUI desktop preview](https://github.com/superaligned-to/supercode/releases/tag/gui-v2.0.19). Repository access is required while this repository is private. Draft releases may contain only the platforms built so far; use an attached package or build locally below.

| Platform | Download and install |
| --- | --- |
| Windows x64 | Run `Supercode_*_x64-setup.exe`. The installer adds Supercode to the Start menu and installs WebView2 if needed. Alternatively, extract the Windows ZIP and run `supercode-gui.exe`. |
| macOS Apple Silicon | Open `Supercode_*_aarch64.dmg` and drag Supercode into Applications. |
| macOS Intel | Open `Supercode_*_x64.dmg` and drag Supercode into Applications. |
| Ubuntu / Debian x64 | `sudo apt install ./Supercode_*_amd64.deb` |
| Fedora / Enterprise Linux 10 x64 | `sudo dnf install ./Supercode-*.rpm` |
| Linux x64 AppImage | Install the host WebKitGTK 4.1 runtime, then `chmod +x Supercode_*.AppImage` and run it. See [Linux installation](docs/install.md). |

Windows packages are unsigned; macOS packages are ad-hoc signed without Apple notarization. The operating system may require approval to open these preview builds. Every release includes `SHA256SUMS`. Updates are installed manually from GitHub Releases.

For release maintainers, [releasing](docs/releasing.md) describes the build matrix and tag commands. To build locally, follow the prerequisites below.

## Status

The GUI is a client of the Supercode server, like the TUI. It reaches the server through the generated `@supercode/client` contract, and the server owns sessions, execution, tools, approvals, credentials, and Codex/Claude harness processes. If no local service is registered, the native shell can ask the installed `supercode` binary to start the background service; that bootstraps the server only and never transfers harness ownership to the desktop app. The GUI is not yet a full replacement for the TUI: it must not be described as one until each missing capability has an accessible UI equivalent and test evidence. Capability-level parity is tracked in Endurance tickets END-1195 (current-TUI parity matrix), END-1196 to END-1198 and END-1172.

| Area | State | Evidence |
| --- | --- | --- |
| Inherited from the Monocode snapshot | Editor, file pane, terminal, worktrees, Git and GitHub integration, settings and the Tauri shell | Imported suite; see [UPSTREAM.md](UPSTREAM.md) |
| Supercode integration | Adapter and transport on `@supercode/client`, native discovery of the live local or stable service, provider and model catalog, `/connect`, text prompts, server-backed MCP, skills and runtime settings | Recorded unit, native and probe runs in [UPSTREAM.md](UPSTREAM.md); `scripts/probe-supercode-server.ts` against a live server |
| Legacy migration code | Historical desktop records, SSH remote client and local assistants remain as migration code. Direct Codex and Claude CLI adapters are not supported alternatives: new work goes through the server | [trim candidates](docs/trim-candidates.md) |
| Deferred | Title generation, richer tool-row activity mapping, remaining panels from the trim ledger, a browser-only run against a remote server, and reconnect and detach checks across GUI and TUI | Not implemented or not validated |
| Release | Preview builds from the root `gui-release` workflow; Windows unsigned, macOS ad-hoc signed, no updater feed. The workflow gates builds on version, root check and GUI tests, asserts the AppImage uses host libraries, and verifies the release set against `SHA256SUMS` before publishing. `release:rollback` checks that a prior commit is a redeployable ancestor. Not yet done: AppImage launch on real Wayland/X11 hosts, signing, Coolify backup/restore and rollback drills, HTTPS smoke | [releasing](docs/releasing.md); `test/release-gate.test.ts`, `test/appimage-host-libs.test.ts` |

Recorded test, build and probe results are not interactive desktop validation. No platform build in this document has been validated by hand on a running desktop unless [UPSTREAM.md](UPSTREAM.md) says so, and a build on one operating system does not validate the others.

Use `/models` to browse models and `/connect` (or **Connect provider** in the picker) to connect regular Supercode model providers with an API key or sign-in, including custom model endpoints. Those flows do not configure Codex or Claude Code harnesses; see [server-owned harnesses](../../docs/harnesses.md). See [provider setup](docs/providers.md).

The port is still in progress: some session activity and other surfaces are incomplete. The app has its own identity (`dev.supercode.gui`), settings, and session database; it does not migrate another application's data. The native executable is `supercode-gui` (`supercode-gui.exe` on Windows). Legacy SSH host auto-installation is unavailable; local Supercode service discovery and, when necessary, server bootstrap are the supported starting points.

### Server-owned harnesses

Codex and Claude Code are owned by the server, not the desktop app. The server selects the executable, reads its local configuration and absolute profile path, uses the server-local authentication context for launch, starts and stops the contained process, and retains the durable conversation binding. The GUI never launches a provider process, probes a local binary, sends credentials or profile paths, or imports a provider profile.

The GUI renders the server's redacted readiness, atomic snapshot, durable replay, and live updates through the public client contract. An unmarked historical local Codex or Claude record is a transcript-only legacy archive; opening one cannot create, bind, import, resume, or recover a server harness process. A GUI reconnect or disconnect never transfers process ownership. If the server marks an unfinished provider delivery `recovery-required`, the GUI presents that state but does not replay or resume it; recovery is not silently automatic.

## Install the prerequisites

Build on the operating system you want to run. These instructions cover native Windows x64, macOS Apple Silicon/Intel, and Linux. Linux's AppImage repacking helper currently requires x86_64.

All platforms need Git, [Node.js](https://nodejs.org/en/download) 22.12+ (24 LTS works), [Bun](https://bun.sh/docs/installation) **1.4.2** (the root `packageManager` pin), and a stable [Rust toolchain](https://rustup.rs/). Bun installs the JavaScript workspace; Cargo installs native dependencies during the first desktop build. No global Tauri CLI is needed.

### Windows (PowerShell)

Install the tools you do not already have:

```powershell
winget install --id Git.Git --exact
winget install --id OpenJS.NodeJS.LTS --exact
winget install --id Rustlang.Rustup --exact
winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install --id Microsoft.EdgeWebView2Runtime --exact
```

An existing Visual Studio installation with **Desktop development with C++**, the MSVC compiler, and a Windows SDK satisfies the build-tools requirement. WebView2 is already present on many machines. These are the [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/#windows).

Open a new PowerShell window after installation, then:

```powershell
npm.cmd install --global bun@1.4.2
rustup default stable-msvc
bun --version
rustc --version
```

If a tool is still unrecognized, restart the terminal or editor so it inherits the updated `PATH`. Use native Windows tools for a Windows executable; WSL produces Linux artifacts.

### macOS

Install the [Node.js LTS package](https://nodejs.org/en/download), then install Apple's command-line tools, Bun, and Rust:

```sh
xcode-select --install
# Finish the command-line tools installer before building.
curl -fsSL https://bun.com/install | bash -s "bun-v1.4.2"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

Open a new terminal. The default Rust toolchain builds for your Mac's architecture. The [Tauri macOS prerequisites](https://v2.tauri.app/start/prerequisites/#macos) describe the Xcode alternative.

### Linux

Install Git, curl, unzip, and [Node.js](https://nodejs.org/en/download) 22.12+ using your distribution or the official Node instructions. Then install Bun and Rust:

```sh
curl -fsSL https://bun.com/install | bash -s "bun-v1.4.2"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

Open a new terminal. After cloning below, run the matching native-dependency helper **from the repository root**:

```sh
# Ubuntu / Debian: compiler, WebKitGTK 4.1, GTK, OpenSSL, and packaging tools
bun run --cwd packages/gui setup:linux:deb

# Fedora / Enterprise Linux 10: native libraries and RPM build tools
bun run --cwd packages/gui setup:linux:fedora
```

Choose one helper for your distribution. They use `sudo` when needed. The Fedora helper enables EPEL/CRB on Enterprise Linux 10; EL 9 and older are unsupported by that helper. For other distributions, install the matching [Tauri Linux prerequisites](https://v2.tauri.app/start/prerequisites/#linux).

## Clone and install dependencies

These commands work on every platform. If you already have this checkout, start in its root and run only `bun install --frozen-lockfile`:

```sh
git clone https://github.com/superaligned-to/supercode.git
cd supercode
bun install --frozen-lockfile
```

The root `bun.lock` owns all JavaScript workspace dependencies, including the GUI. Do not run `npm install` or `npm ci` inside this package. The first install and Rust build can take several minutes and require several GB of disk space.

## Run the desktop app

From the repository root:

```sh
bun run --cwd packages/gui tauri dev
```

Tauri starts Vite and opens the native desktop window. Keep the terminal running; press Ctrl+C to stop. `bun run --cwd packages/gui dev` starts only the web preview and cannot provide the native filesystem, terminal, or service-discovery features.

To use the **Supercode** agent, start the local server from a second terminal at the repository root:

```sh
bun run dev service start
```

The GUI discovers the live `local` or `stable` service registration under `~/.local/state/supercode/` (`%USERPROFILE%\.local\state\supercode\` on Windows). Use `/connect` in the GUI or **Connect provider** in its model picker, then choose a model under Supercode. Provider connections are shared with the TUI's `/connect` and `/settings` flows described in the [root quickstart](../../README.md#quickstart-5-minutes). To stop the source-run service later, run `bun run dev service stop`.

You can open the GUI without a server or provider credentials. Agent execution requires a configured Supercode server. The GUI has no local Codex or Claude Code fallback, even when either CLI is installed and authenticated on the desktop machine. No `.env` file is required just to build and open the GUI.

## Build and install the desktop app

Run the command for your current platform from the repository root:

| Platform | Build command | Output under `packages/gui/target/release/` |
| --- | --- | --- |
| Windows | `bun run --cwd packages/gui build:windows` | `supercode-gui.exe` and `bundle/nsis/*-setup.exe` |
| macOS | `bun run --cwd packages/gui build:macos` | `bundle/macos/Supercode.app` and `bundle/dmg/*.dmg` |
| Ubuntu / Debian x86_64 | `bun run --cwd packages/gui build:linux` | `bundle/deb/*.deb` and `bundle/appimage/*.AppImage` |
| Fedora / Enterprise Linux 10 | `bun run --cwd packages/gui build:fedora` | `bundle/rpm/*.rpm` |

The scripts build the web assets, compile Rust, and package the native application. Updater artifacts are disabled for local builds, so no updater signing key is required. Build outputs are ignored by Git. macOS and Linux instructions must be verified on those platforms; a Windows build does not validate them.

**Windows:** open the generated `*-setup.exe` to install for the current user, or launch the built application directly:

```powershell
Start-Process -FilePath .\packages\gui\target\release\supercode-gui.exe
```

**macOS:** open the generated DMG and drag Supercode into Applications. For a local run without installing:

```sh
open packages/gui/target/release/bundle/macos/Supercode.app
```

**Linux:** install the package built for your distribution, then launch Supercode from your applications menu:

```sh
# Ubuntu / Debian
sudo apt install ./packages/gui/target/release/bundle/deb/*.deb

# Fedora / Enterprise Linux 10
sudo dnf install ./packages/gui/target/release/bundle/rpm/*.rpm

# Or run the AppImage (requires the host's WebKitGTK 4.1 runtime)
chmod +x packages/gui/target/release/bundle/appimage/*.AppImage
./packages/gui/target/release/bundle/appimage/*.AppImage
```

For just a native executable without an installer, use `bun run --cwd packages/gui tauri build --no-bundle`. Add `--debug` for a faster development build; its executable is under `packages/gui/target/debug/`.

## Checks and troubleshooting

From the repository root:

```sh
bun run check                         # canonical repository lint + typecheck
bun run --cwd packages/gui typecheck  # focused GUI typecheck (tsgo, never tsc)
bun run --cwd packages/gui test       # GUI's Vitest suite
bun run --cwd packages/gui build      # web assets only
bun run --cwd packages/gui verify:appimage [file]  # after build:linux: no bundled libraries, notices present
bun run --cwd packages/gui release:rollback <ref>  # prior commit is an ancestor with consistent versions
```

For native checks, run `cargo check --locked` or `cargo test --locked` from `packages/gui`. The native workspace sits outside Bun/turbo; `bun install` and the TypeScript checks do not compile it.

- **Windows linker or SDK missing:** modify Visual Studio/Build Tools to include Desktop development with C++ and a Windows SDK, then reopen the terminal. Ensure `rustup show` selects an MSVC toolchain.
- **Rust compiler too old:** run `rustup update stable`, then rebuild using the checked-in `Cargo.lock`.
- **Port 1420 is occupied:** stop the existing Vite/Tauri development session before running another.
- **No Supercode server connected:** start the service separately as above. Opening the desktop client alone does not start it.
- **Linux missing WebKitGTK/GTK libraries:** rerun your distribution's setup helper. The repacked AppImage uses host system libraries.

## Boundaries

This package is client code: it may depend on `@supercode/schema`, `@supercode/protocol`, and `@supercode/client`, and never on `@supercode/core`, `@supercode/server`, or `@supercode/cli`. `test/import-boundaries.test.ts` enforces this.

The `test` script uses Vitest to preserve the imported suite. The commands in this README apply to this Bun monorepo; historical import details live in `UPSTREAM.md`.
