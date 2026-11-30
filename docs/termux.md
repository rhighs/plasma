# Termux (Android)

Plasma runs inside [Termux](https://termux.dev) on 64-bit ARM Android. It behaves as on Linux, with these differences:

- Links open with `termux-open-url` (from the `termux-tools` package) unless `$BROWSER` is set.
- File copies and the disk-space readout use the `cp` and `df` on `PATH`, since Android has no `/bin`.
- The store lock uses `flock` directly, since Rust's `File::try_lock` is unsupported on Android.
- When `TERMUX_VERSION` is set in a local session (without `SSH_TTY`), Plasma skips the Kitty keyboard enhancement probe (`CSI ? u`) at startup.
- Clipboard writes (`/copy`, `/copy-command`) use OSC 52, which Termux handles directly without `termux-api`.
- Keep Plasma open in Termux while work is active. Use `termux-wake-lock` for long turns with the screen off.

## Mobile and narrow terminals

Termux viewports commonly run at 32–60 columns wide and shrink to 10–18 rows when the Android soft keyboard opens:

- Below 60 columns, the status bar drops secondary fields first and keeps the model, context percentage, active goal, and waiting/agent counts.
- While a turn runs, the working strip clips long activity labels before the elapsed timer and interrupt hint so controls stay visible.
- Overlays, `/settings`, `/help`, permission prompts, and multi-question forms adapt column widths, keep `enter` and `esc` hints visible, and pin permission actions or compact choices on short viewports while wrapping long commands.
- Slash and `@` completion popups stay bounded above the composer border so they never cover the prompt on short inline or fullscreen screens, and the welcome orb steps down by both width and height.
- Use `--inline` (or `/mode inline`) if you prefer Termux's native touch scrollback and selection over fullscreen mouse scrolling.

## Validation limits

Automated layout tests and desktop PTY drives cover narrow mobile widths, short heights, `NO_COLOR`/ASCII tiers, and `TERMUX_VERSION` startup detection, but cannot exercise real Android hardware. Touch keyboard resize/IME behavior, native Termux scrollback selection, `termux-open-url`, and on-device `./install.sh` builds still require verification on an Android device or emulator running Termux.

## Build on the device

```sh
pkg install rust clang git
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

`clang` is needed for the bundled TLS code.

## Cross-compile from a desktop

With the [Android NDK](https://developer.android.com/ndk) installed at `$NDK`:

```sh
rustup target add aarch64-linux-android
TC="$NDK/toolchains/llvm/prebuilt/$(uname -s | tr A-Z a-z)-x86_64/bin"
export CC_aarch64_linux_android="$TC/aarch64-linux-android24-clang"
export AR_aarch64_linux_android="$TC/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TC/aarch64-linux-android24-clang"
cargo build --release --target aarch64-linux-android -p plasma-cli --bin plasma
```

Copy `target/aarch64-linux-android/release/plasma` to a directory on your device that is on `PATH`, for example `~/.local/bin`.
