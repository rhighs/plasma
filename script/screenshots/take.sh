#!/usr/bin/env bash
# Regenerates docs/screenshots from the built binary against the smoke mock provider (isolated XDG dirs, tmux + headless Chrome).
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
out="${OUT:-$repo/docs/screenshots}"
mkdir -p "$out"
chrome="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
bin="$repo/packages/cli/dist/supercode"
port="${SHOTS_PORT:-$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')}"

root="$(mktemp -d "${TMPDIR:-/tmp}/supercode-shots.XXXXXX")"
session="supercode-shots-$$"
cleanup() {
  tmux kill-session -t "$session" 2>/dev/null || true
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache" "$bin" service stop >/dev/null 2>&1 || true
  [ "${KEEP:-0}" = 1 ] || rm -rf "$root"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
mkdir -p "$XDG_CONFIG_HOME/supercode" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$root/acme-api/src"

PORT="$port" bun "$repo/script/smoke/mock-openai.ts" >"$root/mock.log" 2>&1 &
mock_pid=$!
for _ in $(seq 1 30); do
  curl -fsS "http://127.0.0.1:$port/v1/models" >/dev/null 2>&1 && break
  kill -0 "$mock_pid" 2>/dev/null || { cat "$root/mock.log" >&2; exit 1; }
  sleep 0.2
done
curl -fsS "http://127.0.0.1:$port/v1/models" >/dev/null

cat >"$root/supercode.json" <<EOF
{
  "provider": {
    "mock": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Mock",
      "options": { "baseURL": "http://127.0.0.1:$port/v1", "apiKey": "shots", "chunkTimeout": 4000 },
      "models": { "mock-model": { "name": "Mock", "tool_call": true, "limit": { "context": 128000, "output": 8000 } } }
    }
  },
  "model": "mock/mock-model"
}
EOF

(cd "$root/acme-api" && git init -q -b main && printf 'export const sum = (a, b) => a + b\n' >src/calc.js && echo "# demo" >README.md && git add . && git -c user.email=s@s -c user.name=s commit -qm init)

screen() { tmux capture-pane -p -t "$session"; }
wait_for() {
  local pattern="$1" timeout="${2:-60}" start=$SECONDS
  while ((SECONDS - start < timeout)); do
    screen | grep -q -- "$pattern" && return 0
    sleep 0.4
  done
  echo "timed out waiting for '$pattern'" >&2
  screen >&2
  return 1
}
keys() { tmux send-keys -t "$session" "$@"; }
typ() { tmux send-keys -t "$session" -l "$1"; sleep 0.3; }
shot() {
  local name="$1"
  sleep "${2:-0.8}"
  tmux capture-pane -e -N -p -t "$session" >"$root/$name.ans"
  bun "$here/ansi2xterm.ts" "$root/$name.ans" "$root/$name.html" "$name"
  "$chrome" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 --window-size=1052,650 --virtual-time-budget=10000 --screenshot="$out/$name.png" "file://$root/$name.html" >/dev/null 2>&1
  echo "shot $name"
}

launch() {
  printf '{ "theme": { "name": "%s" } }\n' "$1" >"$XDG_CONFIG_HOME/supercode/cli.json"
  tmux kill-session -t "$session" 2>/dev/null || true
  sleep 1
  rm -rf "$XDG_DATA_HOME" "$XDG_STATE_HOME" && mkdir -p "$XDG_DATA_HOME" "$XDG_STATE_HOME"
  tmux new-session -d -s "$session" -x 120 -y 36 \
    "cd '$root/acme-api' && XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' XDG_CACHE_HOME='$XDG_CACHE_HOME' SUPERCODE_CONFIG='$root/supercode.json' '$bin' '$root/acme-api' --standalone 2>>'$root/stderr.log'; sleep 60"
  wait_for "auto" 90
  sleep 1.5
}

launch darkened
shot home-dark 1.5

typ "/"
shot slash-popup
keys C-u
sleep 0.3
typ "/nope fix it"
shot unknown-command
keys C-u
sleep 0.3

keys F1
wait_for "workflows" 10 || true
shot help
keys Escape
sleep 0.5

typ "/models"
keys Enter
wait_for "Mock" 10 || true
shot model-picker
keys Escape
sleep 0.5


typ "run a tool please"
keys Enter
wait_for "smoke-tool-ok\|Ran" 60 || true
typ "write big file"
keys Enter
wait_for "Wrote big.txt" 60 || true
shot session-dark 1.5

keys C-x l
wait_for "sessions for" 10
shot session-picker
keys C-d
wait_for "Press ctrl+d again to confirm" 10
shot session-confirm
keys Escape
sleep 0.5
keys Escape
sleep 0.5

typ "/btw what was the last task?"
keys Enter
wait_for "The last task was writing a large file." 60
wait_for "f fork" 10
shot btw-answer
keys f
wait_for "Fork" 20 || true
shot btw-fork 1.5

typ "/settings"
keys Enter
wait_for "General" 10 || true
shot settings-general
keys Right
shot settings-appearance
keys Escape
sleep 0.5

typ "/workflow ultra add a mul helper to src/calc.js"
keys Enter
sleep 4
shot workflow-inline 0.5
typ "/workflow status"
keys Enter
sleep 1.5
shot workflow-graph

for theme in brightened catppuccin-mocha tokyo-night gruvbox-dark rose-pine-dawn github-light; do
  launch "$theme"
  shot "home-$theme" 1.5
  typ "run a tool please"
  keys Enter
  wait_for "smoke-tool-ok\|Ran" 60 || true
  shot "session-$theme" 1.5
done
