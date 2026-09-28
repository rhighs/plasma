#!/usr/bin/env bash
# Measures TUI startup time, idle CPU and RSS with the mock provider, driven through tmux.
#   script/smoke/tui-bench.sh [idle-seconds]      (SUPERCODE_BIN=./bin/supercode to measure the built binary)
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
root="$(mktemp -d "${TMPDIR:-/tmp}/supercode-bench.XXXXXX")"
session="supercode-bench-$$"
port="${SMOKE_PORT:-48124}"
idle="${1:-10}"

cleanup() {
  tmux kill-session -t "$session" 2>/dev/null || true
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  rm -rf "$root"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$root/project"
PORT="$port" bun "$repo/script/smoke/mock-openai.ts" >"$root/mock.log" 2>&1 &
mock_pid=$!
cat >"$root/supercode.json" <<EOF
{
  "provider": { "mock": { "npm": "@ai-sdk/openai-compatible", "name": "Mock",
    "options": { "baseURL": "http://127.0.0.1:$port/v1", "apiKey": "bench" },
    "models": { "mock-model": { "name": "Mock", "tool_call": true, "limit": { "context": 128000, "output": 8000 } } } } },
  "model": "mock/mock-model"
}
EOF
(cd "$root/project" && git init -q && echo x >x && git add . && git -c user.email=b@b -c user.name=b commit -qm init)

cmd="${SUPERCODE_BIN:+$(cd "$repo" && realpath "$SUPERCODE_BIN")}"
cmd="${cmd:-bun run --cwd $repo/packages/cli src/index.ts}"
start=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
tmux new-session -d -s "$session" -x 120 -y 36 \
  "cd '$root/project' && XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' XDG_CACHE_HOME='$XDG_CACHE_HOME' SUPERCODE_CONFIG='$root/supercode.json' exec $cmd '$root/project' --standalone"
until tmux capture-pane -p -t "$session" | grep -q "Mock"; do sleep 0.05; done
ready=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')

if [ "${SESSION:-0}" = 1 ]; then
  tmux send-keys -t "$session" -l "hello"
  sleep 0.3
  tmux send-keys -t "$session" Enter
  until tmux capture-pane -p -t "$session" | grep -q "smoke-ok: hello"; do sleep 0.05; done
fi
pane_pid=$(tmux list-panes -t "$session" -F '#{pane_pid}')
pids="$pane_pid $(pgrep -P "$pane_pid" | tr '\n' ' ')"
sleep 2
cpu_before=$(ps -o cputime= -p $(echo $pids | tr ' ' ',') | awk -F: '{ s += ($1 * 60) + $2 } END { printf "%.2f", s }')
sleep "$idle"
cpu_after=$(ps -o cputime= -p $(echo $pids | tr ' ' ',') | awk -F: '{ s += ($1 * 60) + $2 } END { printf "%.2f", s }')
rss=$(ps -o rss= -p $(echo $pids | tr ' ' ',') | awk '{ s += $1 } END { printf "%.0f", s / 1024 }')

awk -v s="$start" -v r="$ready" -v a="$cpu_before" -v b="$cpu_after" -v i="$idle" -v m="$rss" 'BEGIN {
  printf "startup_to_render_s=%.2f idle_cpu_percent=%.1f rss_mib=%d\n", r - s, (b - a) / i * 100, m
}'
