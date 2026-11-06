#!/bin/sh
set -e
cd "$(dirname "$0")"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64 | Darwin-x86_64 | Linux-x86_64 | Linux-aarch64 | Linux-arm64) ;;
  MINGW* | MSYS* | CYGWIN*)
    echo "On Windows, run install.ps1 from PowerShell: powershell -ExecutionPolicy Bypass -File install.ps1" >&2
    exit 1
    ;;
  *)
    echo "plasma installs on macOS and Linux (glibc or musl) for x86_64 and arm64, and on Windows x64 with install.ps1; this host is $(uname -s) $(uname -m)." >&2
    exit 1
    ;;
esac
command -v bun >/dev/null || { echo "bun is required: https://bun.sh" >&2; exit 1; }
want=$(sed -n 's/.*"packageManager": *"bun@\([^"]*\)".*/\1/p' package.json)
have=$(bun --version)
[ "$have" = "$want" ] || {
  echo "plasma needs bun $want (found $have); its lockfile patches fail on other versions." >&2
  echo "Install it with: curl -fsSL https://bun.sh/install | bash -s \"bun-v$want\"" >&2
  exit 1
}
command -v cargo >/dev/null || { echo "cargo is required to build plasma-tui: https://rustup.rs" >&2; exit 1; }
bun install --frozen-lockfile
bun run fix:dependencies
bun run build
bun run link
bin=${PLASMA_BIN_DIR:-$HOME/.local/bin}
echo
echo "Built packages/cli/dist/plasma and its client packages/cli/dist/plasma-tui"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Add $bin to PATH: export PATH=\"$bin:\$PATH\"" ;;
esac
echo "Uninstall with: (cd \"$(pwd)\" && bun run unlink)"
