#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
export DRIVE_DIR PLASMA_BIN
DRIVE_DIR=$(mktemp -d)
PLASMA_BIN=$(cd "${1:-$here/../../target/debug}" && pwd)/plasma
id=inline-redraw-$$
drive() { "$here/drive.py" -S "$id" "$@"; }
pane() { tmux -L "plasma-drive-$id" -f /dev/null "$@"; }
cleanup() {
    drive stop >/dev/null 2>&1 || :
    rm -f "$DRIVE_DIR/bin/plasma"
    rmdir "$DRIVE_DIR/bin" "$DRIVE_DIR"
}
trap cleanup EXIT
mkdir "$DRIVE_DIR/bin"
cat >"$DRIVE_DIR/bin/plasma" <<'SH'
#!/bin/sh
for i in $(seq 1 50); do printf 'shell-history-%s\n' "$i"; done
exec "$PLASMA_BIN" "$@"
SH
chmod +x "$DRIVE_DIR/bin/plasma"
drive start --inline --size 100x35 --name "$id" --bin-dir "$DRIVE_DIR/bin" --env "PLASMA_BIN=$PLASMA_BIN" -q
check() {
    pane capture-pane -p -t main:0.0 -S - | awk -v long="$1" '
        /^shell-history-/ { if ($0 != "shell-history-" ++shell) bad = 1 }
        /::say redraw-reply/ { prompt++ }
        /^ *redraw-reply *$/ { reply++ }
        /redraw-draft/ { draft++ }
        /LINE [0-9][0-9][0-9][0-9]/ { if ($NF + 0 != lines++) bad = 1 }
        END { exit (bad || shell != 50 || prompt != 1 || reply != 1 || draft != 1 || lines != long) }
    ' || { drive screen --scrollback --full >&2; exit 1; }
}
drive submit '::say redraw-reply' -q
drive wait-for '^ *redraw-reply *$' --history
for lines in 0 70; do
    if [ "$lines" != 0 ]; then
        drive keys C-u -q
        drive submit "::long $lines" -q
        drive wait-for "END-OF-LONG $lines" --history
    fi
    drive type redraw-draft -q
    check "$lines"
    before=$(pane display-message -p -t main:0.0 '#{history_size}')
    for _ in 1 2; do
        drive keys C-l -q
        check "$lines"
        test "$(pane display-message -p -t main:0.0 '#{history_size}')" = "$before"
    done
done
