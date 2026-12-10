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

The installer places `plasma` in `~/.local/share/plasma/bin/plasma` and links `$PREFIX/bin/plasma` (already on Termux's `PATH`). If the latest tagged release has no Android tarball yet, `install.sh` falls back to `dev`. Run `plasma update` to upgrade later.

## Small and mobile screens

Phone terminals commonly sit at 32 to 60 columns wide and shrink to 10 to 18 rows when the touch keyboard opens:

- Below 60 columns, the status bar omits effort, cost, path, and `calls expanded`, drops secondary telemetry first (disk, RAM, CPU, idle/active governor), and keeps the model, compact context (`ctx N%`), active goal, and subagent/`bg`/waiting/queued indicators.
- Active turn strips truncate long activity labels before the elapsed clock and interrupt hint so controls stay legible.
- Overlays, `/settings`, `/help`, and multi-field forms reflow columns, keep `enter` and `esc` hints visible, wrap long lines, and pin action rows on short screens.
- Completion popups for `/` and `@` clamp above the composer border so they stay clear of the prompt, and the top plasma orb scales down for narrow or short viewports.
- Run with `--inline` (or switch **Screen** to `inline` in `/settings`) if you prefer Termux's native touch scrollback and text selection over fullscreen scrolling.

## Hosted verification

**Android verification** runs on pull requests, pushes to `main`, and manual dispatches. To verify a branch without opening a pull request, select **Actions** > **Android verification** in GitHub, choose **Run workflow**, select the branch, then run it. The build jobs use the Android NDK to compile debug binaries for API 24 and check each binary's CPU type and Android dynamic linker. The two runtime jobs use those same artifacts:

- **ARM64:** A native ARM64 Ubuntu runner executes the ARM64 binary in [Termux's container](https://github.com/termux/termux-docker). This checks the Android loader and Termux userspace on a Linux host kernel, not the Android app sandbox.
- **x86_64:** A hardware-accelerated Android 11 emulator installs the checksum-pinned Termux debug APK and starts the app to unpack its bootstrap. `adb shell run-as com.termux` runs the x86_64 binary as the app user with the Termux shell and prefix. It does not open an interactive Plasma session.

Each runtime job checks `plasma --version` and writes and reads back a config value in a fresh home directory. The `release` workflow also builds API 24 release tarballs for `aarch64-linux-android` and `x86_64-linux-android` and installs and runs the ARM64 tarball with `install.sh` in the Termux container before publishing. A successful build alone is not a runtime result. Neither runtime job tests an ARM64 Android device, an on-device build, soft-keyboard resizing, IME input, touch selection, or `termux-open-url`. Desktop layout and PTY tests cover narrow screens and `TERMUX_VERSION` startup detection separately.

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
