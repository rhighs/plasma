#!/usr/bin/env sh
set -eu

is_android() {
  [ -n "${TERMUX_VERSION:-}" ] || [ "$(uname -o 2>/dev/null || true)" = "Android" ]
}

repo=${PLASMA_REPO:-rhighs/plasma}
github_base=${PLASMA_GITHUB_BASE:-https://github.com}
data_home=${XDG_DATA_HOME:-$HOME/.local/share}
dst=${PLASMA_INSTALL_DIR:-$data_home/plasma/bin}
if [ -n "${PLASMA_BIN_DIR:-}" ]; then
  bin=$PLASMA_BIN_DIR
elif is_android && [ -n "${PREFIX:-}" ]; then
  bin=$PREFIX/bin
else
  bin=$HOME/.local/bin
fi

pick_id() {
  id=${PLASMA_CODESIGN_IDENTITY:-}
  if [ -z "$id" ]; then
    identities=$(security find-identity -v -p codesigning 2>/dev/null || true)
    id=$(printf '%s\n' "$identities" | sed -n '/Plasma Local Signing/s/^ *[0-9]*) \([0-9A-F]\{40\}\) .*/\1/p' | head -n 1)
  fi
  if [ -z "$id" ]; then
    id=-
    echo "ad-hoc signed: set PLASMA_CODESIGN_IDENTITY or install a 'Plasma Local Signing' certificate for a stable macOS signing identity"
  fi
}

sign_bin() {
  codesign --force --sign "$id" --identifier dev.plasma.plasma "$1"
  codesign --verify "$1"
}

tmp=""
staged=""
cleanup() {
  if [ -n "$staged" ]; then
    rm -f "$staged"
  fi
  if [ -n "$tmp" ]; then
    rm -rf "$tmp"
  fi
}
trap cleanup EXIT INT TERM

install_binary() {
  src=$1
  mkdir -p "$dst" "$bin"
  staged="$dst/.plasma.new.$$"
  cp "$src" "$staged"
  chmod 0755 "$staged"
  if [ "$(uname -s)" = Darwin ] && ! is_android; then
    pick_id
    sign_bin "$staged"
  fi
  mv -f "$staged" "$dst/plasma"
  staged=""
  dst_real=$(CDPATH='' cd -- "$dst" && pwd -P)
  bin_real=$(CDPATH='' cd -- "$bin" && pwd -P)
  if [ "$dst_real" != "$bin_real" ]; then
    ln -sf "$dst_real/plasma" "$bin/plasma"
    echo "Installed plasma in $dst and linked $bin/plasma"
  else
    echo "Installed plasma in $dst"
  fi
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "Add $bin to PATH: export PATH=\"$bin:\$PATH\"" ;;
  esac
}

detect_target() {
  os=$(uname -s)
  arch=$(uname -m)
  if is_android; then
    case "$arch" in
      aarch64|arm64) echo "aarch64-linux-android" ;;
      x86_64|amd64) echo "x86_64-linux-android" ;;
      *)
        echo "unsupported Android architecture: $arch (build from source with pkg install rust clang git)" >&2
        exit 1
        ;;
    esac
    return
  fi
  if [ "$os" = "Linux" ] && command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
    echo "musl Linux detected (no prebuilt glibc release will run here); build from source with cargo" >&2
    exit 1
  fi
  case "$os:$arch" in
    Darwin:arm64|Darwin:aarch64) echo "aarch64-apple-darwin" ;;
    Darwin:x86_64) echo "x86_64-apple-darwin" ;;
    Linux:x86_64|Linux:amd64) echo "x86_64-unknown-linux-gnu" ;;
    Linux:aarch64|Linux:arm64) echo "aarch64-unknown-linux-gnu" ;;
    *)
      echo "unsupported platform: $os $arch (build from source with cargo)" >&2
      exit 1
      ;;
  esac
}

fetch() {
  url=$1
  out=$2
  token=${GITHUB_TOKEN:-${GH_TOKEN:-}}
  if [ -n "$token" ]; then
    case "$url" in
      https://*)
        rest=${url#https://}
        authority=${rest%%/*}
        authority=${authority%%\?*}
        authority=${authority%%#*}
        case "$authority" in
          *@*) token="" ;;
          *)
            host=${authority%:443}
            host=$(printf '%s' "$host" | tr '[:upper:]' '[:lower:]')
            case "$host" in
              github.com|api.github.com) ;;
              *.githubusercontent.com)
                sub=${host%.githubusercontent.com}
                case "$sub" in
                  ""|*[!a-z0-9.-]*|*..*|.*|*.) token="" ;;
                esac
                ;;
              *) token="" ;;
            esac
            ;;
        esac
        ;;
      *) token="" ;;
    esac
  fi
  if [ -n "$token" ]; then
    curl -fsSL -H "Authorization: Bearer $token" "$url" -o "$out"
  else
    curl -fsSL "$url" -o "$out"
  fi
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{ print $1 }'
  else
    echo "sha256sum or shasum is required to verify the download" >&2
    exit 1
  fi
}

make_tmp_dir() {
  if [ -z "${TMPDIR:-}" ] && [ -n "${PREFIX:-}" ] && [ -d "$PREFIX/tmp" ]; then
    TMPDIR=$PREFIX/tmp mktemp -d
  else
    mktemp -d
  fi
}

lookup_checksum() {
  awk -v f="$1" '{ sub(/\r$/, ""); file=$2; sub(/^\*/, "", file); sub(/^\.\//, "", file); if (file == f) { print tolower($1); exit } }' "$2"
}

install_from_source() {
  if ! command -v cargo >/dev/null 2>&1; then
    if is_android; then
      echo "cargo is required: pkg install rust clang" >&2
    else
      echo "cargo is required: https://rustup.rs" >&2
    fi
    exit 1
  fi
  cargo build --release --locked -p plasma-cli --bin plasma
  target_dir=${CARGO_TARGET_DIR:-target}
  install_binary "$target_dir/release/plasma"
}

install_from_release() {
  command -v curl >/dev/null 2>&1 || { echo "curl is required" >&2; exit 1; }
  command -v tar >/dev/null 2>&1 || { echo "tar is required" >&2; exit 1; }

  target=$(detect_target)
  asset="plasma-${target}.tar.gz"
  tmp=$(make_tmp_dir)

  channel=${PLASMA_CHANNEL:-stable}
  if [ -n "${PLASMA_RELEASE_BASE:-}" ]; then
    base="$PLASMA_RELEASE_BASE"
  elif [ -n "${PLASMA_VERSION:-}" ]; then
    base="${github_base}/${repo}/releases/download/${PLASMA_VERSION}"
  elif [ "$channel" = "dev" ] || [ "$channel" = "latest" ]; then
    base="${github_base}/${repo}/releases/download/dev"
  elif [ "$channel" = "stable" ]; then
    base="${github_base}/${repo}/releases/latest/download"
  else
    echo "unknown PLASMA_CHANNEL '$channel'; use stable or dev" >&2
    exit 1
  fi

  can_fallback_dev=0
  if [ -z "${PLASMA_RELEASE_BASE:-}" ] && [ -z "${PLASMA_VERSION:-}" ] && [ "$channel" = "stable" ]; then
    can_fallback_dev=1
  fi

  expected=""
  if fetch "${base}/checksums.txt" "$tmp/checksums.txt" 2>/dev/null; then
    expected=$(lookup_checksum "$asset" "$tmp/checksums.txt")
  elif [ "$can_fallback_dev" -eq 1 ]; then
    echo "no stable release found; falling back to dev channel" >&2
    base="${github_base}/${repo}/releases/download/dev"
    can_fallback_dev=0
    fetch "${base}/checksums.txt" "$tmp/checksums.txt"
    expected=$(lookup_checksum "$asset" "$tmp/checksums.txt")
  else
    echo "failed to download release checksums from ${base}" >&2
    exit 1
  fi

  if [ -z "$expected" ] && [ "$can_fallback_dev" -eq 1 ]; then
    echo "no stable release binary for ${target} yet; falling back to dev channel" >&2
    base="${github_base}/${repo}/releases/download/dev"
    fetch "${base}/checksums.txt" "$tmp/checksums.txt"
    expected=$(lookup_checksum "$asset" "$tmp/checksums.txt")
  fi

  if [ -z "$expected" ]; then
    echo "checksum for ${asset} not found in checksums.txt" >&2
    exit 1
  fi

  fetch "${base}/${asset}" "$tmp/${asset}"

  actual=$(sha256_file "$tmp/${asset}" | tr '[:upper:]' '[:lower:]')
  if [ "$actual" != "$expected" ]; then
    echo "checksum mismatch for ${asset}: expected ${expected}, got ${actual}" >&2
    exit 1
  fi

  tar -xzf "$tmp/${asset}" -C "$tmp"
  install_binary "$tmp/plasma"
  rm -rf "$tmp"
  tmp=""
}

script_dir=""
if [ -n "${0:-}" ] && [ -f "$0" ]; then
  script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
fi

if [ -z "${PLASMA_FROM_RELEASE:-}" ] && [ -n "$script_dir" ] && [ -f "$script_dir/Cargo.toml" ] && [ -d "$script_dir/crates/plasma-cli" ]; then
  cd "$script_dir"
  install_from_source
else
  install_from_release
fi
