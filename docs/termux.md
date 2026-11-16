# Termux (Android)

Plasma runs inside [Termux](https://termux.dev) on 64-bit ARM Android. It behaves as on Linux, with these differences:

- Links open with `termux-open-url` (from the `termux-tools` package) unless `$BROWSER` is set.
- File copies and the disk-space readout use the `cp` and `df` on `PATH`, since Android has no `/bin`.
- The store lock uses `flock` directly, since Rust's `File::try_lock` is unsupported on Android.
- `plasma service` installs nothing: Android has neither launchd nor systemd. Run `plasma` as usual; the server it starts stays up while Termux is running. Use `termux-wake-lock` to keep long turns alive with the screen off.

## Build on the device

```sh
pkg install rust clang git
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

`clang` is needed for the bundled SQLite and TLS code, and to generate the workflow engine's bindings, which have no prebuilt Android version.

## Cross-compile from a desktop

With the [Android NDK](https://developer.android.com/ndk) installed at `$NDK`:

```sh
rustup target add aarch64-linux-android
TC="$NDK/toolchains/llvm/prebuilt/$(uname -s | tr A-Z a-z)-x86_64/bin"
export CC_aarch64_linux_android="$TC/aarch64-linux-android24-clang"
export AR_aarch64_linux_android="$TC/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TC/aarch64-linux-android24-clang"
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android="--target=aarch64-linux-android24 --sysroot=$TC/../sysroot"
cargo build --release --target aarch64-linux-android -p plasma-cli -p plasma-tui
```

Copy `target/aarch64-linux-android/release/plasma` and `plasma-tui` into the same directory on the device, for example `~/.local/bin`.

## Verified

The cross-compiled binaries run in the `termux/termux-docker:aarch64` image: `plasma run` starts the detached server, completes a tool round against a local provider, a second `plasma serve` is refused by the store lock, `plasma stop` stops the server, and the TUI draws its composer and status line.
