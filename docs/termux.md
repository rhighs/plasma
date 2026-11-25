# Termux (Android)

Plasma runs inside [Termux](https://termux.dev) on 64-bit ARM Android. It behaves as on Linux, with these differences:

- Links open with `termux-open-url` (from the `termux-tools` package) unless `$BROWSER` is set.
- File copies and the disk-space readout use the `cp` and `df` on `PATH`, since Android has no `/bin`.
- The store lock uses `flock` directly, since Rust's `File::try_lock` is unsupported on Android.
- Keep Plasma open in Termux while work is active. Use `termux-wake-lock` for long turns with the screen off.

## Build on the device

```sh
pkg install rust clang git
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

`clang` is needed for the bundled SQLite and TLS code.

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
