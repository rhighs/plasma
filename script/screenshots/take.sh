#!/usr/bin/env bash
# Regenerates docs/screenshots from the Rust binary against the smoke mock
# provider (isolated XDG dirs, a real PTY, headless Chrome).
#   script/screenshots/take.sh
#   PLASMA_TUI_BIN=./target/release/plasma-tui script/screenshots/take.sh
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
root="$(mktemp -d "${TMPDIR:-/tmp}/plasma-shots.XXXXXX")"
port="${SHOTS_PORT:-48993}"
keep="${KEEP:-0}"

cleanup() {
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  [ "$keep" = 1 ] || rm -rf "$root"
}
trap cleanup EXIT

if [ -z "${PLASMA_TUI_BIN:-}" ]; then
  PLASMA_TUI_BIN="$repo/target/debug/plasma-tui"
fi
if [ ! -x "$PLASMA_TUI_BIN" ]; then
  echo "build the client first: cargo build -p plasma-tui" >&2
  exit 1
fi

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$root/project/src" "$root/project/.plasma/workflows"
cd "$root/project"
cat >.plasma/workflows/smoke.ts <<'WORKFLOW'
export const meta = {
  name: "smoke",
  description: "demo smoke workflow",
  phases: [{ title: "Greet", detail: "say hello" }, { title: "Check", detail: "read it back" }],
}

export default async (ctx) => {
  ctx.phase("Greet")
  const greeting = await ctx.task({ title: "Greeter", prompt: "workflow greeting" })
  ctx.phase("Check")
  const check = await ctx.task({ title: "Checker", prompt: "sleepy workflow check" })
  return { text: `${greeting.text} ${check.text}` }
}
WORKFLOW
git init -q -b main
printf 'export const sum = (a, b) => a + b\n' >src/calc.js
printf '# demo\n' >README.md
git add .
git -c user.email=s@s -c user.name=s commit -qm "chore: screenshot fixture"
cd "$repo"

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
      "options": { "baseURL": "http://127.0.0.1:$port/v1", "apiKey": "shots", "chunkTimeout": 4000 },
      "models": { "mock-model": { "name": "Mock", "tool_call": true, "limit": { "context": 128000, "output": 8000 } } }
    }
  },
  "model": "mock/mock-model",
  "agents": { "helper": { "mode": "subagent", "description": "Smoke helper" } },
  "plugins": ["$repo/script/smoke/plugin"]
}
EOF

SMOKE_ROOT="$root" REPO="$repo" PLASMA_TUI_BIN="$PLASMA_TUI_BIN" \
  bun "$repo/script/screenshots/tui-rust.ts"
