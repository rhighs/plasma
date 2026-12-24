# Termux (Android)

Plasma targets [Termux](https://termux.dev) on 64-bit ARM and x86_64 Android. It follows Linux behavior with a few platform adaptations:

- URLs open via `termux-open-url` (from `termux-tools`) unless `$BROWSER` is set.
- Atomic file writes preserve permissions in-process via `std::fs::set_permissions` (no external `cp` subprocess). Workspace disk space uses `statvfs` directly with no external `df` subprocess.
- Store locks call `flock` directly because Rust's `File::try_lock` is unavailable on Android.
- When `TERMUX_VERSION` is set locally (without `SSH_TTY`), startup skips the Kitty keyboard protocol probe (`CSI ? u`).
- Keep Termux active while turns run. Use `termux-wake-lock` before locking the screen during long tasks.

## Install

Prebuilt Android binaries (API 24+):

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | sh
```

Rolling builds from `main`:

```sh
curl -fsSL https://raw.githubusercontent.com/rhighs/plasma/main/install.sh | PLASMA_CHANNEL=dev sh
```

The installer places `plasma` in `~/.local/share/plasma/bin/plasma` and links `$PREFIX/bin/plasma` (already on Termux's `PATH`). If the latest tagged release has no Android tarball yet, `install.sh` falls back to `dev`. Rerun the installer to upgrade later.

## Small and mobile screens

Phone terminals commonly sit at 32 to 60 columns wide and shrink to 10 to 18 rows when the touch keyboard opens:

- Below 60 columns, the status bar omits effort, cost, path, and `calls expanded`, drops secondary telemetry first (disk, RAM, CPU, idle/active governor), and keeps the model, compact context (`ctx N%`), active goal, and subagent/`bg`/waiting/queued indicators.
- Active turn strips always show the elapsed clock and interrupt hint. When space runs out the activity label is truncated first, then `no output for Ns` is dropped.
- Overlays, `/settings`, `/help`, and multi-field forms reflow columns, keep `enter` and `esc` hints visible, wrap long lines, and pin action rows on short screens.
- Completion popups for `/` and `@` clamp above the composer border so they stay clear of the prompt, and the top plasma orb scales down for narrow or short viewports.
- Run with `--inline` (or switch **Screen** to `inline` in `/settings`) if you prefer Termux's native touch scrollback and text selection over fullscreen scrolling.

## Building on the device

```sh
pkg install rust clang git
git clone https://github.com/rhighs/plasma
cd plasma
./install.sh
```

`clang` is required to build the bundled TLS dependencies.

## Cross-compiling from a desktop

With the [Android NDK](https://developer.android.com/ndk) located at `$NDK`:

```sh
rustup target add aarch64-linux-android
TC="$NDK/toolchains/llvm/prebuilt/$(uname -s | tr A-Z a-z)-x86_64/bin"
export CC_aarch64_linux_android="$TC/aarch64-linux-android24-clang"
export AR_aarch64_linux_android="$TC/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TC/aarch64-linux-android24-clang"
cargo build --release --target aarch64-linux-android -p plasma-cli --bin plasma
```

Copy `target/aarch64-linux-android/release/plasma` to a directory on your device's `PATH`, such as `$PREFIX/bin`.
