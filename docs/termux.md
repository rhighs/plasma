# Termux (Android)

Plasma runs inside [Termux](https://termux.dev) on 64-bit ARM Android. It follows Linux behavior with a few platform adaptations:

- URLs open via `termux-open-url` (from `termux-tools`) unless `$BROWSER` is set.
- File copy helpers look up `cp` on `PATH` because Android has no `/bin`. Workspace disk space uses `statvfs` directly with no external `df` subprocess.
- Store locks call `flock` directly because Rust's `File::try_lock` is unavailable on Android.
- When `TERMUX_VERSION` is set locally (without `SSH_TTY`), startup skips the Kitty keyboard protocol probe (`CSI ? u`).
- Clipboard commands (`/copy`, `/copy-command`) emit OSC 52 sequences, which Termux handles natively without `termux-api`.
- Keep Termux active while turns run. Use `termux-wake-lock` before locking the screen during long tasks.

## Small and mobile screens

Phone terminals commonly sit at 32 to 60 columns wide and shrink to 10 to 18 rows when the touch keyboard opens:

- Below 60 columns, the status bar drops secondary telemetry first (disk, RAM, CPU, tokens, cost, path) and keeps the model, context usage, active goal, and agent/waiting indicators.
- Active turn strips truncate long activity labels before the elapsed clock and interrupt hint so controls stay legible.
- Overlays, `/settings`, `/help`, permission requests, and multi-field forms reflow columns, keep `enter` and `esc` hints visible, wrap long commands, and pin action rows on short screens.
- Completion popups for `/` and `@` clamp above the composer border so they stay clear of the prompt, and the top plasma orb scales down for narrow or short viewports.
- Run with `--inline` (or `/mode inline`) if you prefer Termux's native touch scrollback and text selection over fullscreen scrolling.

## Testing limits

Automated layout checks and desktop PTY runs cover narrow widths, short heights, `NO_COLOR`/ASCII rendering, and `TERMUX_VERSION` startup detection, but they cannot simulate Android hardware. Soft-keyboard resizing, IME input, touch selection, `termux-open-url`, and on-device builds still need checks on a physical Android device or emulator.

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

Copy `target/aarch64-linux-android/release/plasma` to a directory on your device's `PATH`, such as `~/.local/bin`.
