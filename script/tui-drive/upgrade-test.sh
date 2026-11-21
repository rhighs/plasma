#!/bin/sh
# A TUI whose server restarts as another build re-execs itself on the same
# session with its draft intact. Needs debug binaries (the version hook is
# debug-only), tmux and python3. Exits non-zero on failure.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
d="$here/drive.py -S upg$$"
vf=$(mktemp)
trap '$d stop >/dev/null 2>&1 || true; rm -f "$vf"' EXIT

fail() { echo "FAIL: $1" >&2; $d screen >&2 || true; exit 1; }

"$here/drive.py" start --name "upg$$" --env "PLASMA_TEST_VERSION_FILE=$vf" >/dev/null
$d submit "::say hello-upgrade" >/dev/null
$d wait-for "hello-upgrade" --timeout 20 >/dev/null
$d wait-idle >/dev/null
$d type "draft-keepme" >/dev/null
sleep 1.5
sid=$($d api /api/session | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"][0]["id"])')
starts() { $d logs tui | grep -c ' start plasma-tui ' || true; }
before=$(starts)

echo "9.9.9-upgraded" > "$vf"
$d server restart >/dev/null
$d wait-for "server upgraded to 9.9.9-upgraded; restart plasma" --timeout 30 >/dev/null || fail "no upgrade notice"

after=$(starts)
[ "$after" -eq $((before + 1)) ] || fail "expected one re-exec, start lines $before -> $after"
$d screen | grep -q "draft-keepme" || fail "draft lost"
$d screen | grep -q "hello-upgrade" || fail "session lost"
$d logs tui | grep -q "session=$sid" || fail "not on session $sid"
echo ok
