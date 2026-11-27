#!/bin/sh
# Run against a debug build (optional bin-dir argument).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
id=inline-history-wheel-$$
export DRIVE_DIR
DRIVE_DIR=$(mktemp -d)
drive() { "$here/drive.py" -S "$id" "$@"; }
pane() { tmux -L "plasma-drive-$id" -f /dev/null "$@"; }
flags() {
    pane display-message -p -t main:0.0 \
        '#{alternate_on}:#{mouse_any_flag}:#{mouse_standard_flag}:#{mouse_sgr_flag}'
}
history() { pane capture-pane -p -t main:0.0 -S - -E -1; }
body() { pane capture-pane -p -t main:0.0 -S 21 -E 28; }
cleanup() { drive stop >/dev/null 2>&1 || :; rmdir "$DRIVE_DIR"; }
trap cleanup EXIT

drive start --name "$id" --size 100x30 --inline --bin-dir "${1:-$here/../../target/debug}" -q >/dev/null
drive submit '::long 70' -q
drive wait-for 'END-OF-LONG 70' --history
drive submit '::say after-long-answer' -q
drive wait-for '^ *after-long-answer *$' --history
drive type pinned-inline-draft -q
test "$(flags)" = 0:0:0:0
native_history=$(history)
test -n "$native_history"

drive keys PageUp -q
drive wait-for 'history.*Esc to return'
test "$(flags)" = 0:1:1:1
before=$(body)
drive mouse wheel-up 25 29 -q # The hint, not the history text.
test "$(body)" = "$before"
drive mouse wheel-up 25 24 -N 2 -q
test "$(body)" != "$before"
drive mouse wheel-down 25 24 -N 2 -q
test "$(body)" = "$before"

drive keys Escape -q
drive wait-for pinned-inline-draft
test "$(flags)" = 0:0:0:0
test "$(history)" = "$native_history"

drive keys PageUp -q
test "$(flags)" = 0:1:1:1
drive tui kill --signal TERM >/dev/null
test "$(pane display-message -p -t main:0.0 '#{pane_dead}')" = 1
test "$(flags)" = 0:0:0:0
