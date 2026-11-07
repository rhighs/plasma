#!/bin/sh
set -e
cd "$(dirname "$0")"
command -v cargo >/dev/null || { echo "cargo is required: https://rustup.rs" >&2; exit 1; }
cargo build --release --locked -p plasma-cli -p plasma-tui
dst=${PLASMA_INSTALL_DIR:-$HOME/.local/share/plasma/bin}
bin=${PLASMA_BIN_DIR:-$HOME/.local/bin}
mkdir -p "$dst" "$bin"
# Copy beside the target, then rename over it: a running binary is never
# written in place (ETXTBSY, and a corrupted code signature on macOS).
for f in plasma plasma-tui; do
  cp "target/release/$f" "$dst/.$f.new"
  mv -f "$dst/.$f.new" "$dst/$f"
done
ln -sf "$dst/plasma" "$bin/plasma"
echo "Installed plasma and plasma-tui in $dst and linked $bin/plasma"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Add $bin to PATH: export PATH=\"$bin:\$PATH\"" ;;
esac
echo "Uninstall with: rm -rf \"$dst\" \"$bin/plasma\""
