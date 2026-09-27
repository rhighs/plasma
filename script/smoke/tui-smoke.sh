#!/usr/bin/env bash
# End-to-end TUI smoke test against a mock OpenAI-compatible provider, driven through tmux.
# Uses isolated XDG directories; never touches the user's real config or data.
#   script/smoke/tui-smoke.sh            # runs the CLI from source
#   OCL_BIN=./bin/ocl script/smoke/tui-smoke.sh
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
root="$(mktemp -d "${TMPDIR:-/tmp}/ocl-smoke.XXXXXX")"
session="ocl-smoke-$$"
port="${SMOKE_PORT:-48123}"
log="$root/screen.log"

cleanup() {
  tmux kill-session -t "$session" 2>/dev/null || true
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  [ "${KEEP:-0}" = 1 ] || rm -rf "$root"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$root/project"

PORT="$port" bun "$repo/script/smoke/mock-openai.ts" >"$root/mock.log" 2>&1 &
mock_pid=$!

cat >"$root/opencode.json" <<EOF
{
  "provider": {
    "mock": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Mock",
      "options": { "baseURL": "http://127.0.0.1:$port/v1", "apiKey": "smoke" },
      "models": { "mock-model": { "name": "Mock", "tool_call": true, "limit": { "context": 128000, "output": 8000 } } }
    }
  },
  "model": "mock/mock-model"
}
EOF

(cd "$root/project" && git init -q && echo "# smoke" >README.md && git add . && git -c user.email=s@s -c user.name=s commit -qm init)

cmd="${OCL_BIN:+$(cd "$repo" && realpath "$OCL_BIN")}"
cmd="${cmd:-bun run --cwd $repo/packages/cli src/index.ts}"
tmux new-session -d -s "$session" -x 120 -y 36 \
  "cd '$root/project' && XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' XDG_CACHE_HOME='$XDG_CACHE_HOME' OPENCODE_CONFIG='$root/opencode.json' $cmd '$root/project' --standalone --dangerously-skip-permissions 2>'$root/stderr.log'; sleep 30"

screen() { tmux capture-pane -p -t "$session" -S -200; }
wait_for() {
  local pattern="$1" timeout="${2:-60}" start=$SECONDS
  while ((SECONDS - start < timeout)); do
    if screen | grep -q -- "$pattern"; then return 0; fi
    sleep 0.5
  done
  echo "FAIL: timed out waiting for '$pattern'" >&2
  screen >"$log"
  cat "$log" >&2
  echo "--- stderr ---" >&2
  tail -40 "$root/stderr.log" >&2 || true
  exit 1
}
type_prompt() {
  tmux send-keys -t "$session" -l "$1"
  sleep 0.3
  tmux send-keys -t "$session" Enter
}
step() { printf '%-44s' "$1"; }
ok() { printf 'ok (%ss)\n' "$1"; }

t0=$SECONDS
step "TUI renders"
wait_for "Mock" 90
ok $((SECONDS - t0))

t=$SECONDS
step "prompt streams a reply"
type_prompt "hello"
wait_for "smoke-ok: hello" 60
ok $((SECONDS - t))

t=$SECONDS
step "tool call runs and result returns"
type_prompt "please use a tool"
wait_for "tool said: smoke-tool-ok" 60
ok $((SECONDS - t))

t=$SECONDS
step "Esc interrupts a hanging stream"
type_prompt "hang now"
wait_for "working on it" 60
sleep 1
tmux send-keys -t "$session" Escape
wait_for "esc interrupt" 5 || true
for _ in $(seq 1 40); do
  screen | grep -q "esc interrupt" || break
  sleep 0.5
done
if screen | grep -q "esc interrupt"; then
  echo "FAIL: session still running after Esc" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "Esc kills a running shell tool"
type_prompt "run a long command"
wait_for "sleep 4242" 60
for _ in $(seq 1 20); do
  pgrep -f "sleep 4242" >/dev/null && break
  sleep 0.25
done
pgrep -f "sleep 4242" >/dev/null || { echo "FAIL: shell tool process never started" >&2; exit 1; }
tmux send-keys -t "$session" Escape
for _ in $(seq 1 40); do
  screen | grep -q "esc interrupt" || pgrep -f "sleep 4242" >/dev/null || break
  sleep 0.25
done
if screen | grep -q "esc interrupt" || pgrep -f "sleep 4242" >/dev/null; then
  echo "FAIL: shell tool still running after Esc" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "new prompt after Esc works"
type_prompt "after esc"
wait_for "smoke-ok: after esc" 60
ok $((SECONDS - t))

echo "smoke passed in $((SECONDS - t0))s"
