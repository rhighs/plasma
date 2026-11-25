#!/bin/sh
set -e
cd "$(dirname "$0")"
command -v cargo >/dev/null || { echo "cargo is required: https://rustup.rs" >&2; exit 1; }
cargo build --release --locked -p plasma-cli --bin plasma
dst=${PLASMA_INSTALL_DIR:-$HOME/.local/share/plasma/bin}
bin=${PLASMA_BIN_DIR:-$HOME/.local/bin}
mkdir -p "$dst" "$bin"
# A stable signing identity keeps macOS from treating each build as a new app.
pick_id() {
  id=${PLASMA_CODESIGN_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/^ *[0-9]*) \([0-9A-F]\{40\}\) .*/\1/p' | head -n 1)}
  if [ -z "$id" ]; then
    id=-
    echo "ad-hoc signed: macOS will ask again after each reinstall; run script/codesign-setup once for a stable identity"
  fi
}
sign_bin() {
  codesign --force --sign "$id" --identifier dev.plasma.plasma "$1"
  codesign --verify "$1"
}

# Copy beside the target, then rename over it: a running binary is never
# written in place (ETXTBSY, and a corrupted code signature on macOS).
cp "target/release/plasma" "$dst/.plasma.new"
if [ "$(uname)" = Darwin ]; then
  pick_id
  sign_bin "$dst/.plasma.new"
fi
mv -f "$dst/.plasma.new" "$dst/plasma"
ln -sf "$dst/plasma" "$bin/plasma"
echo "Installed plasma in $dst and linked $bin/plasma"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Add $bin to PATH: export PATH=\"$bin:\$PATH\"" ;;
esac
echo "Uninstall with: rm -f \"$dst/plasma\" \"$bin/plasma\""
