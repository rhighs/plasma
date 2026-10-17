# Build Supercode GUI from source

The [GUI README](../README.md) includes prerequisites for Windows, macOS, and Linux, plus installation and troubleshooting. [UPSTREAM.md](../UPSTREAM.md) preserves source provenance.

Run the following commands from the **Supercode repository root**, not this package:

```sh
bun install --frozen-lockfile
bun run --cwd packages/gui tauri dev
```

To use the Supercode agent, start the server separately with `bun run dev service start` and configure a provider. The desktop client discovers the service; it does not start one.

## Native packages

Install your platform's [prerequisites](../README.md#install-the-prerequisites), then choose its build command:

| Platform | Command |
| --- | --- |
| Windows | `bun run --cwd packages/gui build:windows` |
| macOS | `bun run --cwd packages/gui build:macos` |
| Ubuntu / Debian x86_64 | `bun run --cwd packages/gui build:linux` |
| Fedora / Enterprise Linux 10 | `bun run --cwd packages/gui build:fedora` |

Build outputs are under `packages/gui/target/release/`; installers are under `bundle/`. See [build and installation instructions](../README.md#build-and-install-the-desktop-app) for filenames and launch commands.

`build:linux` repacks the AppImage to use the host's WebKitGTK 4.1 stack. The helper supports x86_64 hosts. The Fedora dependency helper enables the additional repositories needed on Enterprise Linux 10; EL 9 and older are unsupported.

Use `bun run --cwd packages/gui tauri build --no-bundle` to build only the native executable. `bun run --cwd packages/gui build` builds only the web assets.

## Configuration and checks

- [tauri.conf.json](../src-tauri/tauri.conf.json) contains the shared application and bundle configuration.
- [tauri.linux.conf.json](../src-tauri/tauri.linux.conf.json) and [tauri.windows.conf.json](../src-tauri/tauri.windows.conf.json) load automatically on their platforms.
- Tauri's frontend hooks use Bun and the root workspace lockfile.
- Updater endpoints are empty and updater artifacts are disabled. Builds do not need an updater signing key. The root [GUI release workflow](../../../.github/workflows/gui-release.yml) builds the native packages; see [releasing](releasing.md).

Run `bun run check` at the repository root. Run the GUI suite with `bun run --cwd packages/gui test`. Native checks (`cargo check --locked`, `cargo test --locked`) run from `packages/gui` and are separate from Bun/turbo.
