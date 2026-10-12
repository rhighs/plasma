#!/usr/bin/env bash
# End-to-end TUI smoke test against a mock OpenAI-compatible provider, driven through tmux.
# Covers settings, streaming, tool calls, Ctrl+C interrupts, ask rules without a
# prompt, and Escape dismissing question prompts.
# Uses isolated XDG directories and service port; never touches the user's real config or data.
#   script/smoke/tui-smoke.sh            # runs the CLI from source
#   SUPERCODE_BIN=./bin/supercode script/smoke/tui-smoke.sh
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
root="$(mktemp -d "${TMPDIR:-/tmp}/supercode-smoke.XXXXXX")"
session="supercode-smoke-$$"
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
click_row() {
  local row
  row=$(tmux capture-pane -p -t "$session" | grep -n -m1 -- "$1" | cut -d: -f1)
  [ -n "$row" ] || { echo "FAIL: '$1' not on screen" >&2; screen >&2; exit 1; }
  tmux send-keys -t "$session" -l $'\e[<0;8;'"$row"'M'$'\e[<0;8;'"$row"'m'
}
step() { printf '%-52s' "$1"; }
ok() { printf 'ok (%ss)\n' "$1"; }

t0=$SECONDS
step "TUI renders"
wait_for "Mock" 90
ok $((SECONDS - t0))

t=$SECONDS
step "the prompt block ends at its status line"
# The keybind hint row and the MCP/plugin failure row are gone; nothing renders under the status line.
screen | grep -q "ctrl+p commands" && { echo "FAIL: hint row still shown" >&2; screen >&2; exit 1; }
screen | grep -q "mcp servers" && { echo "FAIL: hint row still shown" >&2; screen >&2; exit 1; }
ok $((SECONDS - t))

t=$SECONDS
step "F1 help lists every leader command"
tmux send-keys -t "$session" F1
wait_for "autonomy" 10
# The sheet opens on the orientation rows; the keys section is below. Walk down to it and count.
for _ in $(seq 1 40); do tmux send-keys -t "$session" Down; sleep 0.05; done
leader_rows=$(screen | grep -c "ctrl+x")
[ "$leader_rows" -ge 5 ] || { echo "FAIL: F1 help listed too few leader commands ($leader_rows)" >&2; screen >&2; exit 1; }
# Every leader command is listed; test/component/help-dialog.test.tsx checks that exhaustively.
tmux send-keys -t "$session" Escape
# The help footer hint is the reliable "dialog is gone" signal even after scrolling.
wait_gone "esc close" 10
ok $((SECONDS - t))

t=$SECONDS
step "discovered model is listed"
type_prompt "/models"
wait_for "mock-discovered" 30
tmux send-keys -t "$session" Escape
sleep 0.5
ok $((SECONDS - t))

t=$SECONDS
step "/settings opens the settings page"
type_prompt "/settings"
wait_for "type to search" 20
wait_for "Scrollbar" 10
tmux send-keys -t "$session" Right
wait_for "Theme" 10
tmux send-keys -t "$session" Escape
wait_gone "type to search" 10
ok $((SECONDS - t))

t=$SECONDS
step "<leader>, opens settings"
tmux send-keys -t "$session" C-x
sleep 0.2
tmux send-keys -t "$session" ,
wait_for "type to search" 10
tmux send-keys -t "$session" Escape
wait_gone "type to search" 10
ok $((SECONDS - t))

t=$SECONDS
step "prompt streams a reply"
type_prompt "hello"
wait_for "smoke-ok: hello" 60
ok $((SECONDS - t))

t=$SECONDS
step "prompt suggestion is shown and tab accepts it"
wait_for "run the tests" 30
tmux send-keys -t "$session" Tab
sleep 0.3
tmux send-keys -t "$session" Enter
wait_for "smoke-ok: run the tests" 60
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
wait_for "Wrote big.txt (+450 -0)" 10
screen | grep -q "more lines, click to show all" && { echo "FAIL: write cell expanded by default" >&2; exit 1; }
click_row "Wrote big.txt (+450 -0)"
wait_for "more lines, click to show all" 10
ok $((SECONDS - t))

t=$SECONDS
step "Ctrl+C interrupts a hanging stream"
type_prompt "hang now"
wait_for "working on it" 60
sleep 1
tmux send-keys -t "$session" C-c
wait_for "ctrl+c interrupt" 5 || true
for _ in $(seq 1 40); do
  screen | grep -q "ctrl+c interrupt" || break
  sleep 0.5
done
if screen | grep -q "ctrl+c interrupt"; then
  echo "FAIL: session still running after Ctrl+C" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "Ctrl+C kills a running shell tool"
type_prompt "run a long command"
wait_for "sleep 4242" 60
for _ in $(seq 1 20); do
  pgrep -f "sleep 4242" >/dev/null && break
  sleep 0.25
done
pgrep -f "sleep 4242" >/dev/null || { echo "FAIL: shell tool process never started" >&2; exit 1; }
tmux send-keys -t "$session" C-c
for _ in $(seq 1 40); do
  screen | grep -q "ctrl+c interrupt" || pgrep -f "sleep 4242" >/dev/null || break
  sleep 0.25
done
if screen | grep -q "ctrl+c interrupt" || pgrep -f "sleep 4242" >/dev/null; then
  echo "FAIL: shell tool still running after Ctrl+C" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "new prompt after Ctrl+C works"
type_prompt "after interrupt"
wait_for "smoke-ok: after interrupt" 60
ok $((SECONDS - t))

t=$SECONDS
step "search finds tool output and its reply"
tmux send-keys -t "$session" C-x
sleep 0.2
tmux send-keys -t "$session" f
wait_for "search session" 10
sleep 0.3
tmux send-keys -t "$session" -l "smoke-tool"
wait_for "2 matches" 10
tmux send-keys -t "$session" Escape
for _ in $(seq 1 20); do
  screen | grep -q "search session" || break
  sleep 0.25
done
if screen | grep -q "search session"; then
  echo "FAIL: search dialog still open after Esc" >&2
  screen >&2
  exit 1
fi
ok $((SECONDS - t))

t=$SECONDS
step "/context shows the context breakdown"
type_prompt "/context"
wait_for "by category" 30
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
step "/goal opens a prompt, continues by default and the claim keeps the goal open"
type_prompt "/goal"
wait_for "session goal" 15
type_prompt "write a haiku"
wait_for "goal: write a haiku" 30
wait_for "goal-seen: working" 30
wait_for "GOAL COMPLETE" 30
sleep 2
continued="$(screen | grep -c "Goal: continuing" || true)"
[ "$continued" = 1 ] || { echo "FAIL: expected one goal continuation, saw $continued" >&2; screen >&2; exit 1; }
# A goal without acceptance criteria never completes through the claim; the user keeps it.
wait_for "goal: write a haiku" 5
ok $((SECONDS - t))

t=$SECONDS
step "goal stays beside usage at 80 columns"
tmux resize-window -t "$session" -x 80 -y 36
wait_for "ctx [0-9]*%.* goal: write a" 15
tmux resize-window -t "$session" -x 120 -y 36
# The leader shortcut deletes the goal; the footer drops it.
tmux send-keys -t "$session" C-x
sleep 0.3
tmux send-keys -t "$session" G
wait_gone "goal: write a haiku" 15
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
step "an ask rule runs the guarded command without a prompt"
type_prompt "guard this"
for _ in $(seq 1 60); do
  [ -e "$root/project/smoke-guarded" ] && break
  screen | grep -q "Permission required" && { echo "FAIL: an ask rule still prompted" >&2; screen >&2; exit 1; }
  sleep 0.5
done
[ -e "$root/project/smoke-guarded" ] || { echo "FAIL: guarded command did not run" >&2; screen >&2; exit 1; }
rm -f "$root/project/smoke-guarded"
wait_gone "ctrl+c interrupt" 30
ok $((SECONDS - t))

t=$SECONDS
step "Escape on a question dismisses the form without interrupting the session"
type_prompt "quiz time"
wait_for "Which smoke color?" 60
tmux send-keys -t "$session" Escape
wait_gone "Which smoke color?" 10
wait_gone "ctrl+c interrupt" 20
type_prompt "after dismissal"
wait_for "smoke-ok: after dismissal" 60
ok $((SECONDS - t))

t=$SECONDS
step "agent roster shows a running child and opens it from the keyboard"
type_prompt "delegate long to a subagent"
wait_for "long background job" 30
wait_for "general.*responding" 10
tmux send-keys -t "$session" C-x
sleep 0.2
tmux send-keys -t "$session" o
wait_for "esc back" 10
tmux send-keys -t "$session" Enter
wait_for "Child session · esc parent" 15
screen | grep -q "general.*responding" || { echo "FAIL: child roster lost the running row" >&2; screen >&2; exit 1; }
tmux send-keys -t "$session" Escape
wait_gone "Child session · esc parent" 15
screen | grep -q "general.*responding" || { echo "FAIL: roster lost after returning" >&2; screen >&2; exit 1; }
ok $((SECONDS - t))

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
