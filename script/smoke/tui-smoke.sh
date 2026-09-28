#!/usr/bin/env bash
# End-to-end TUI smoke test against a mock OpenAI-compatible provider, driven through tmux.
# Covers streaming, tool calls, Esc interrupts, and Esc on permission and question prompts. With
# SUPERCODE_BIN it also restarts the background service while a permission is pending (a background
# service cannot be spawned from source).
# Uses isolated XDG directories and service port; never touches the user's real config or data.
#   script/smoke/tui-smoke.sh            # runs the CLI from source
#   SUPERCODE_BIN=./bin/supercode script/smoke/tui-smoke.sh
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
root="$(mktemp -d "${TMPDIR:-/tmp}/supercode-smoke.XXXXXX")"
session="supercode-smoke-$$"
port="${SMOKE_PORT:-48123}"
service_port=$((port + 1))
log="$root/screen.log"

cleanup() {
  tmux kill-session -t "$session" 2>/dev/null || true
  [ -n "${service_started:-}" ] && "$cmd" service stop >/dev/null 2>&1 || true
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  [ "${KEEP:-0}" = 1 ] || rm -rf "$root"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$root/project"

PORT="$port" bun "$repo/script/smoke/mock-openai.ts" >"$root/mock.log" 2>&1 &
mock_pid=$!

cat >"$root/supercode.json" <<EOF
{
  "provider": {
    "mock": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Mock",
      "options": { "baseURL": "http://127.0.0.1:$port/v1", "apiKey": "smoke", "chunkTimeout": 4000 },
      "models": { "mock-model": { "name": "Mock", "tool_call": true, "limit": { "context": 128000, "output": 8000 } } }
    }
  },
  "model": "mock/mock-model",
  "goal": { "auto_continue": true },
  "permissions": [{ "action": "shell", "resource": "touch *", "effect": "ask" }]
}
EOF

(cd "$root/project" && git init -q && echo "# smoke" >README.md && git add . && git -c user.email=s@s -c user.name=s commit -qm init)

cmd="${SUPERCODE_BIN:+$(cd "$repo" && realpath "$SUPERCODE_BIN")}"
cmd="${cmd:-bun run --cwd $repo/packages/cli src/index.ts}"
launch() {
  tmux new-session -d -s "$session" -x 120 -y 36 \
    "cd '$root/project' && XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' XDG_CACHE_HOME='$XDG_CACHE_HOME' SUPERCODE_CONFIG='$root/supercode.json' $cmd '$root/project' $* 2>>'$root/stderr.log'; sleep 30"
}
launch --standalone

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
wait_gone() {
  local pattern="$1" timeout="${2:-20}" start=$SECONDS
  while ((SECONDS - start < timeout)); do
    if ! screen | grep -q -- "$pattern"; then return 0; fi
    sleep 0.5
  done
  echo "FAIL: '$pattern' still shown after ${timeout}s" >&2
  screen >&2
  exit 1
}
step() { printf '%-52s' "$1"; }
ok() { printf 'ok (%ss)\n' "$1"; }

t0=$SECONDS
step "TUI renders"
wait_for "Mock" 90
ok $((SECONDS - t0))

t=$SECONDS
step "discovered model is listed"
type_prompt "/models"
wait_for "mock-discovered" 30
tmux send-keys -t "$session" Escape
sleep 0.5
ok $((SECONDS - t))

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
step "large write preview is bounded"
type_prompt "write big file"
wait_for "tool said: Created file" 60
wait_for "more lines, click to show all" 10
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

t=$SECONDS
step "search finds tool output and its reply"
tmux send-keys -t "$session" C-x
sleep 0.2
tmux send-keys -t "$session" f
wait_for "Search session" 10
sleep 0.3
tmux send-keys -t "$session" -l "smoke-tool"
wait_for "2 matches" 10
tmux send-keys -t "$session" Escape
for _ in $(seq 1 20); do
  screen | grep -q "Search session" || break
  sleep 0.25
done
if screen | grep -q "Search session"; then
  echo "FAIL: search dialog still open after Esc" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "/context shows the context breakdown"
type_prompt "/context"
wait_for "By category" 30
screen | grep -q "Conversation" || { echo "FAIL: context breakdown has no conversation row" >&2; screen >&2; exit 1; }
screen | grep -q "Next request" || { echo "FAIL: context breakdown has no total" >&2; screen >&2; exit 1; }
tmux send-keys -t "$session" Escape
sleep 0.5
ok $((SECONDS - t))

t=$SECONDS
step "retry now skips a long retry backoff"
type_prompt "ratelimit please"
wait_for "retry now" 60
screen | grep -q "Retrying in" || { echo "FAIL: retry status missing" >&2; screen >&2; exit 1; }
tmux send-keys -t "$session" C-x
tmux send-keys -t "$session" R
wait_for "smoke-ok: ratelimit please" 15
ok $((SECONDS - t))

t=$SECONDS
step "/goal runs, continues once, completes"
type_prompt "/goal set write a haiku"
wait_for "goal: write a haiku" 30
wait_for "goal-seen: working" 30
wait_for "GOAL COMPLETE" 30
sleep 2
continued="$(screen | grep -c "Goal: continuing" || true)"
[ "$continued" = 1 ] || { echo "FAIL: expected one goal continuation, saw $continued" >&2; screen >&2; exit 1; }
type_prompt "/goal done"
wait_for "goal: write a haiku (completed)" 15
ok $((SECONDS - t))

t=$SECONDS
step "goal stays beside usage at 80 columns"
tmux resize-window -t "$session" -x 80 -y 36
wait_for "%) · goal: write a" 15
tmux resize-window -t "$session" -x 120 -y 36
ok $((SECONDS - t))

t=$SECONDS
step "chunkTimeout fails a stalled stream"
type_prompt "hang until the chunk timeout"
wait_for "produced no data for 4s" 30
tmux send-keys -t "$session" Escape
ok $((SECONDS - t))

wait_file() {
  local state="$1" start=$SECONDS
  while ((SECONDS - start < 20)); do
    if [ "$state" = present ] && [ "$(cat "$root/project/undo.txt" 2>/dev/null)" = undo-me ]; then return 0; fi
    if [ "$state" = absent ] && [ ! -e "$root/project/undo.txt" ]; then return 0; fi
    sleep 0.5
  done
  echo "FAIL: undo.txt is not $state" >&2
  screen >&2
  exit 1
}

t=$SECONDS
step "/undo reverts files, redo restores them"
type_prompt "please write a file"
wait_for "file written" 60
wait_file present
type_prompt "/undo"
wait_for "1 message reverted" 30
wait_file absent
# The composer now holds the undone prompt, so redo through its key binding.
tmux send-keys -t "$session" C-x r
wait_file present
for _ in $(seq 1 20); do
  screen | grep -q "message reverted" || break
  sleep 0.5
done
if screen | grep -q "message reverted"; then
  echo "FAIL: revert banner still shown after redo" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "undo keeps a file edited after the turn"
printf mine >"$root/project/undo.txt"
tmux send-keys -t "$session" C-x u
wait_for "Kept 1 file changed since the turn" 30
if [ "$(cat "$root/project/undo.txt")" != mine ]; then
  echo "FAIL: undo overwrote a file edited after the turn" >&2
  exit 1
fi
# Undo puts the reverted prompt back in the composer; clear it so the next prompt starts empty.
tmux send-keys -t "$session" C-c
sleep 0.3
ok $((SECONDS - t))

t=$SECONDS
step "Esc on a permission rejects it and stops the turn"
type_prompt "guard this"
wait_for "Permission required" 60
tmux send-keys -t "$session" Escape
wait_gone "Permission required" 10
wait_gone "esc interrupt" 20
[ ! -e "$root/project/smoke-guarded" ] || { echo "FAIL: rejected command ran" >&2; exit 1; }
type_prompt "after permission"
wait_for "smoke-ok: after permission" 60
ok $((SECONDS - t))

t=$SECONDS
step "shift+tab auto mode runs a guarded command without asking"
tmux send-keys -t "$session" BTab
wait_for "Auto mode" 10
wait_for "Auto · Mock" 10
type_prompt "guard this"
for _ in $(seq 1 60); do
  [ -e "$root/project/smoke-guarded" ] && break
  screen | grep -q "Permission required" && { echo "FAIL: auto mode still asked" >&2; screen >&2; exit 1; }
  sleep 0.5
done
[ -e "$root/project/smoke-guarded" ] || { echo "FAIL: guarded command did not run in auto mode" >&2; screen >&2; exit 1; }
rm -f "$root/project/smoke-guarded"
tmux send-keys -t "$session" BTab
wait_for "Ask mode" 10
wait_for "Ask · Mock" 10
type_prompt "guard this"
wait_for "Permission required" 60
tmux send-keys -t "$session" Escape
wait_gone "Permission required" 10
wait_gone "esc interrupt" 20
[ ! -e "$root/project/smoke-guarded" ] || { echo "FAIL: ask mode ran the guarded command" >&2; exit 1; }
ok $((SECONDS - t))

t=$SECONDS
step "Esc on a question cancels it and stops the turn"
type_prompt "quiz time"
wait_for "Which smoke color?" 60
tmux send-keys -t "$session" Escape
wait_gone "Which smoke color?" 10
wait_gone "esc interrupt" 20
type_prompt "after dismissal"
wait_for "smoke-ok: after dismissal" 60
ok $((SECONDS - t))

if [ -n "${SUPERCODE_BIN:-}" ]; then
  t=$SECONDS
  step "service restart with a pending permission re-asks"
  tmux kill-session -t "$session"
  "$cmd" service set port "$service_port" >/dev/null
  service_started=1
  launch --continue
  wait_for "smoke-ok: after dismissal" 90
  type_prompt "guard across restart"
  wait_for "Permission required" 60
  "$cmd" service restart >/dev/null
  wait_for "Continuing after restart" 90
  wait_for "Permission required" 60
  tmux send-keys -t "$session" Escape
  wait_gone "Permission required" 10
  wait_gone "esc interrupt" 20
  [ ! -e "$root/project/smoke-guarded" ] || { echo "FAIL: rejected command ran" >&2; exit 1; }
  ok $((SECONDS - t))
fi

t=$SECONDS
step "db vacuum refuses while the TUI is open"
if $cmd db vacuum >"$root/vacuum.log" 2>&1 || ! grep -q "in use" "$root/vacuum.log"; then
  echo "FAIL: db vacuum did not refuse a database in use" >&2
  cat "$root/vacuum.log" >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "db vacuum runs once the TUI has exited"
tmux kill-session -t "$session" 2>/dev/null || true
[ -n "${service_started:-}" ] && "$cmd" service stop >/dev/null 2>&1 || true
for _ in $(seq 1 20); do
  $cmd db vacuum >"$root/vacuum.log" 2>&1 && break
  sleep 0.5
done
if ! grep -q "Vacuumed" "$root/vacuum.log"; then
  echo "FAIL: db vacuum did not run after the TUI exited" >&2
  cat "$root/vacuum.log" >&2
  exit 1
fi
ok $((SECONDS - t))

echo "smoke passed in $((SECONDS - t0))s"
