#!/bin/sh
# Exercise the real debug TUI in tmux PTYs, with and without SSH metadata.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin=${1:-$here/../../target/debug}
export DRIVE_DIR
DRIVE_DIR=$(mktemp -d)
id=
drive() { "$here/drive.py" -S "$id" "$@"; }
pane() { tmux -L "plasma-drive-$id" -f /dev/null "$@"; }
cleanup() {
    if [ -n "$id" ]; then drive stop >/dev/null 2>&1 || :; fi
    rmdir "$DRIVE_DIR"
}
trap cleanup EXIT

for mode in fullscreen inline ssh-env; do
    id=pty-resize-$mode-$$
    case $mode in
        fullscreen) set -- ;;
        inline) set -- --inline ;;
        ssh-env) set -- --inline --env SSH_TTY=/dev/ttys000 \
            --env 'SSH_CLIENT=192.0.2.1 12345 22' \
            --env 'SSH_CONNECTION=192.0.2.1 12345 192.0.2.2 22' ;;
    esac
    drive start --name "$id" --size 100x30 --bin-dir "$bin" "$@" -q
    drive submit '::long 70' -q
    drive wait-for 'END-OF-LONG 70' --history
    drive submit '::say after-long-answer' -q
    drive wait-for '^ *after-long-answer *$' --history
    drive type resize-draft -q

    for size in 60x30 110x55 48x12 100x30; do
        drive resize "$size" -q
        drive wait-for 'resize-draft'
        if [ "$mode" != fullscreen ]; then
            # tmux reflows the old screen before Plasma can redraw it.
            tries=0
            until pane capture-pane -p -t main:0.0 -S - | awk '
                /resize-draft/ { drafts++ }
                /END-OF-LONG 70/ { ends++ }
                /LINE [0-9][0-9][0-9][0-9]/ {
                    if ($NF + 0 != lines) bad = 1
                    lines++
                }
                END { exit (bad || drafts != 1 || ends != 1 || lines != 70) }
            '; do
                tries=$((tries + 1))
                if [ "$tries" -ge 40 ]; then
                    echo "$mode $size: expected one draft and all 70 history lines in order" >&2
                    drive screen --scrollback >&2
                    exit 1
                fi
                sleep 0.05
            done
        fi
    done

    if [ "$mode" != fullscreen ]; then
        drive keys PageUp -q
        drive wait-for 'history.*Esc to return'
        for size in 44x18 130x42 20x9 80x22; do
            drive resize "$size" -q
        done
        drive wait-for 'history.*Esc to return'
        drive keys Escape -q
        drive wait-for 'resize-draft'
        if pane capture-pane -p -t main:0.0 -S - | rg -n 'history .*wheel/PgUp'; then
            echo "$mode: history controls leaked into native scrollback" >&2
            exit 1
        fi
    fi

    drive keys C-u -q
    drive submit '::hold resize-stream' -q
    drive wait-for 'holding partial answer'
    # Use raw tmux resize-window for this burst, without drive.py's wait
    # between sizes. The same TUI and PTY remain attached throughout.
    pane resize-window -t main:0 -x 89 -y 32 \; \
        resize-window -t main:0 -x 51 -y 18 \; \
        resize-window -t main:0 -x 103 -y 42
    drive wait-for 'holding partial answer'
    drive provider release resize-stream
    drive wait-for 'holding partial answer.*released tail' --history
    test "$(pane display-message -p -t main:0.0 '#{pane_width}x#{pane_height}:#{pane_dead}:#{alternate_on}')" = \
        "103x42:0:$(if [ "$mode" = fullscreen ]; then echo 1; else echo 0; fi)"
    drive stop >/dev/null
    id=
done

id=pty-resize-tiny-$$
drive start --name "$id" --size 80x5 --inline --bin-dir "$bin" -q
drive type tiny-pane-draft -q
drive wait-for 'tiny-pane-draft'
drive resize 100x30 -q
drive wait-for 'tiny-pane-draft'
