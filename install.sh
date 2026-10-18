#!/bin/sh
set -e
cd "$(dirname "$0")"
command -v bun >/dev/null || { echo "bun is required: https://bun.sh" >&2; exit 1; }
bun install --frozen-lockfile
bun run fix:dependencies
bun run build
bun run link
echo
echo "Installed $HOME/.local/bin/supercode -> $(pwd)/bin/supercode"
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "Add $HOME/.local/bin to PATH: export PATH=\"\$HOME/.local/bin:\$PATH\"" ;;
esac
echo "Uninstall with: (cd $(pwd) && bun run unlink)"
