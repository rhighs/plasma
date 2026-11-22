#!/bin/sh
set -e
cd "$(dirname "$0")"
command -v cargo >/dev/null || { echo "cargo is required: https://rustup.rs" >&2; exit 1; }
cargo build --release --locked -p plasma-cli -p plasma-tui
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
  codesign --force --sign "$id" --identifier "dev.plasma.$1" "$2"
  codesign --verify "$2"
}

# Copy beside the target, then rename over it: a running binary is never
# written in place (ETXTBSY, and a corrupted code signature on macOS).
if [ "$(uname)" = Darwin ]; then pick_id; fi
for f in plasma plasma-tui; do
  cp "target/release/$f" "$dst/.$f.new"
  if [ "$(uname)" = Darwin ]; then sign_bin "$f" "$dst/.$f.new"; fi
  mv -f "$dst/.$f.new" "$dst/$f"
done
ln -sf "$dst/plasma" "$bin/plasma"
echo "Installed plasma and plasma-tui in $dst and linked $bin/plasma"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Add $bin to PATH: export PATH=\"$bin:\$PATH\"" ;;
esac
echo "Uninstall with: rm -rf \"$dst\" \"$bin/plasma\""
