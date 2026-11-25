#!/bin/sh
# Run with matching plasma and plasma-tui binaries (optional bin-dir argument).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
id=agent-enter-$$
export DRIVE_DIR
DRIVE_DIR=$(mktemp -d)
drive() { "$here/drive.py" -S "$id" "$@"; }
cleanup() { drive stop >/dev/null 2>&1 || :; rmdir "$DRIVE_DIR"; }
trap cleanup EXIT

drive start --name "$id" --size 100x30 --bin-dir "${1:-$here/../../target/debug}" -q >/dev/null
drive submit '::spawn 1 --child "::hold composer"' -q
drive wait-for 'child-0 .*writing' --timeout 15
row=$(drive screen --full -n | awk -F '[ |>]+' '/child-0 .*writing/{print $1; exit}')
test -n "$row"
drive mouse click 5 "$row" -q
drive wait-for 'holding partial answer' --timeout 15
drive type '::say composer-enter-ok' -q
# Send an SGR mouse-motion event over the row before pressing Enter once.
hover=$(printf '\033[<35;6;%sM' "$((row + 1))" | od -An -tx1 | tr -d ' \n')
drive keys "hex:$hover" Enter -q
drive provider release composer >/dev/null
drive wait-for '^[ \t]*composer-enter-ok[ \t]*$' --timeout 15
