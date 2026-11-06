#!/usr/bin/env bash
# The Rust TUI release gate: a real PTY, a mock OpenAI-compatible provider and
# an isolated XDG tree. Covers launch, streaming, approval, interrupt, a
# workflow run, relaunch and the session switcher, reconnect, quit, terminal
# restore and credential hygiene. The driver is script/smoke/tui-rust.ts; the
# pty is script/pty-bridge.py, or a tmux pane with SMOKE_TMUX=1.
#
#   script/smoke/tui-rust-smoke.sh                    # target/debug, plain pty
#   SMOKE_TMUX=1 script/smoke/tui-rust-smoke.sh       # inside tmux
#   PLASMA_TUI_BIN=./target/release/plasma-tui script/smoke/tui-rust-smoke.sh
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
root="$(mktemp -d "${TMPDIR:-/tmp}/plasma-rust-smoke.XXXXXX")"
port="${SMOKE_PORT:-48992}"
keep="${KEEP:-0}"

cleanup() {
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  [ "$keep" = 1 ] || rm -rf "$root"
}
trap cleanup EXIT

if [ -z "${PLASMA_TUI_BIN:-}" ]; then
  if [ ! -x "$repo/target/debug/plasma-tui" ]; then
    echo "build the client first: cargo build -p plasma-tui" >&2
    exit 1
  fi
  PLASMA_TUI_BIN="$repo/target/debug/plasma-tui"
fi
if [ ! -x "$PLASMA_TUI_BIN" ]; then
  echo "PLASMA_TUI_BIN is not executable: $PLASMA_TUI_BIN" >&2
  exit 1
fi
command -v python3 >/dev/null || { echo "python3 is required for the PTY harness" >&2; exit 1; }
if [ "${SMOKE_TMUX:-0}" = 1 ]; then
  command -v tmux >/dev/null || { echo "SMOKE_TMUX=1 needs tmux" >&2; exit 1; }
fi

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data"
export XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$root/tmp" "$root/project/.plasma/workflows"

# A server already on the port would answer the readiness probe in place of
# this run's mock, with whatever behaviour its own revision has.
if curl -fsS "http://127.0.0.1:$port/v1/models" >/dev/null 2>&1; then
  echo "port $port already serves a mock provider; stop it or set SMOKE_PORT" >&2
  exit 1
fi
PORT="$port" bun "$repo/script/smoke/mock-openai.ts" >"$root/mock.log" 2>&1 &
mock_pid=$!
for _ in $(seq 1 50); do
  curl -fsS "http://127.0.0.1:$port/v1/models" >/dev/null 2>&1 && break
  kill -0 "$mock_pid" 2>/dev/null || { cat "$root/mock.log" >&2; exit 1; }
  sleep 0.2
done
curl -fsS "http://127.0.0.1:$port/v1/models" >/dev/null

cat >"$root/plasma.json" <<EOF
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
  "agents": { "helper": { "mode": "subagent", "description": "Smoke helper" } },
  "plugins": ["$repo/script/smoke/plugin"]
}
EOF

cat >"$root/project/.plasma/workflows/smoke.ts" <<'WORKFLOW'
export const meta = {
  name: "smoke",
  description: "PTY smoke workflow",
  phases: [{ title: "Greet" }, { title: "Check" }],
}

export default async (ctx) => {
  ctx.phase("Greet")
  const greeting = await ctx.task({ title: "Greeter", prompt: "workflow greeting" })
  ctx.phase("Check")
  const check = await ctx.task({ title: "Checker", prompt: "drowsy workflow check" })
  return { text: `${greeting.text} ${check.text}` }
}
WORKFLOW

(cd "$root/project" && git init -q && echo "# smoke" >README.md && git add . && git -c user.email=s@s -c user.name=s commit -qm "chore: smoke fixture")

SMOKE_ROOT="$root" REPO="$repo" PLASMA_TUI_BIN="$PLASMA_TUI_BIN" \
  bun "$repo/script/smoke/tui-rust.ts"
