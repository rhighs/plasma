#!/usr/bin/env bash
# End-to-end acceptance for workflows, tasks, mailboxes and hooks on the real binary, driven through tmux against
# the mock OpenAI-compatible provider. Runs the managed background service so it can restart it mid-workflow.
# Uses isolated XDG directories, service port and password; never touches the user's real config or data.
#   SUPERCODE_BIN=./bin/supercode script/smoke/workflow-smoke.sh
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
[ -n "${SUPERCODE_BIN:-}" ] || { echo "set SUPERCODE_BIN to the built binary" >&2; exit 2; }
cmd="$(cd "$repo" && realpath "$SUPERCODE_BIN")"
root="$(mktemp -d "${TMPDIR:-/tmp}/supercode-wf.XXXXXX")"
session="supercode-wf-$$"
port="${SMOKE_PORT:-48223}"
service_port=$((port + 1))
password="wf-smoke-$$"
project="$root/project"

cleanup() {
  tmux kill-session -t "$session" 2>/dev/null || true
  "$cmd" service stop >/dev/null 2>&1 || true
  [ -n "${mock_pid:-}" ] && kill "$mock_pid" 2>/dev/null || true
  [ "${KEEP:-0}" = 1 ] || rm -rf "$root"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" XDG_CACHE_HOME="$root/cache"
export SUPERCODE_CONFIG="$root/supercode.json"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$project/.supercode/workflows"

PORT="$port" bun "$repo/script/smoke/mock-openai.ts" >"$root/mock.log" 2>&1 &
mock_pid=$!

cat >"$root/supercode.json" <<EOF
{
  "provider": {
    "mock": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Mock",
      "options": { "baseURL": "http://127.0.0.1:$port/v1", "apiKey": "smoke", "chunkTimeout": 60000 },
      "models": {
        "mock-model": { "name": "Mock", "tool_call": true, "limit": { "context": 128000, "output": 8000 } },
        "mock-fast": { "name": "Mock Fast", "tool_call": true, "limit": { "context": 128000, "output": 8000 } },
        "mock-strong": { "name": "Mock Strong", "tool_call": true, "limit": { "context": 128000, "output": 8000 } }
      }
    }
  },
  "model": "mock/mock-model",
  "model_tiers": {
    "fast": { "providerID": "mock", "model": "mock-fast" },
    "standard": { "providerID": "mock", "model": "mock-model" },
    "strong": { "providerID": "mock", "model": "mock-strong" }
  },
  "workflow": { "verify": ["grep -q 'a + b' calc.js"], "max_parallel": 3 },
  "hooks": {
    "TaskCompleted": [{ "command": "cat >> '$root/hooks.log'; echo >> '$root/hooks.log'" }],
    "BeforeTool": [{ "command": "grep -q forbidden && { echo 'forbidden by hook' >&2; exit 2; } || exit 0", "matcher": "shell" }]
  }
}
EOF

cat >"$project/.supercode/workflows/probe.ts" <<'EOF'
export default {
  description: "e2e probes: hang, explode, timeout, isolate",
  async run(ctx) {
    const mode = ctx.input.trim()
    if (mode === "hang") {
      const done = await ctx.task({ id: "hang", title: "Hanging task", prompt: "hang until stopped" })
      return { text: done.text }
    }
    if (mode === "explode") {
      const done = await ctx.task({ id: "boom", title: "Exploding task", prompt: "explode on first try" })
      return { text: done.text }
    }
    if (mode === "timeout") {
      const slow = await ctx.task({ id: "slow", title: "Slow task", prompt: "hang past the limit", timeout: 3000, optional: true })
      await ctx.message("owner", "timeout-status: " + slow.status)
      return { status: slow.status }
    }
    if (mode === "isolate") {
      const edit = await ctx.task({ id: "edit", title: "Isolated edit", prompt: "isolated edit", isolation: "worktree" })
      const noop = await ctx.task({ id: "noop", title: "Isolated noop", prompt: "say hi", isolation: "worktree" })
      return { edit: edit.status, noop: noop.status }
    }
    return ctx.fail("unknown probe " + mode)
  },
}
EOF

(cd "$project" && git init -q && echo "# wf smoke" >README.md && git add . && git -c user.email=s@s -c user.name=s commit -qm init)

"$cmd" service set port "$service_port" >/dev/null
"$cmd" service set password "$password" >/dev/null

launch() {
  tmux new-session -d -s "$session" -x 170 -y 45 \
    "cd '$project' && XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' XDG_CACHE_HOME='$XDG_CACHE_HOME' SUPERCODE_CONFIG='$SUPERCODE_CONFIG' '$cmd' '$project' $* 2>>'$root/stderr.log'; sleep 60"
}

screen() { tmux capture-pane -p -t "$session" -S -300; }
fail() {
  echo "FAIL: $*" >&2
  screen >"$root/screen.log"
  cat "$root/screen.log" >&2
  echo "--- stderr ---" >&2
  tail -40 "$root/stderr.log" >&2 || true
  exit 1
}
wait_for() {
  local pattern="$1" timeout="${2:-60}" start=$SECONDS
  while ((SECONDS - start < timeout)); do
    if screen | grep -q -- "$pattern"; then return 0; fi
    sleep 0.5
  done
  fail "timed out waiting for '$pattern'"
}
type_prompt() {
  tmux send-keys -t "$session" -l "$1"
  sleep 0.4
  tmux send-keys -t "$session" Enter
}
api() {
  local method="$1" path="$2" body="${3:-}"
  if [ -n "$body" ]; then
    curl -sf -u "supercode:$password" -X "$method" -H 'content-type: application/json' -d "$body" "http://127.0.0.1:$service_port$path"
  else
    curl -sf -u "supercode:$password" -X "$method" "http://127.0.0.1:$service_port$path"
  fi
}
# Evaluates a JS expression against the JSON on stdin; `j` is the parsed value.
js() { bun -e "const j = JSON.parse(await Bun.stdin.text()); const r = ($1); console.log(typeof r === 'string' ? r : JSON.stringify(r))"; }
latest_run() { api GET "/api/session/$sid/workflow" | js 'j.data[0]'; }
run_field() { api GET "/api/session/$sid/workflow" | js "j.data[0]?.$1 ?? ''"; }
wait_run() {
  local want="$1" timeout="${2:-120}" start=$SECONDS status=""
  while ((SECONDS - start < timeout)); do
    status="$(run_field status)"
    if [[ " $want " == *" $status "* ]]; then return 0; fi
    sleep 0.5
  done
  latest_run >&2 || true
  fail "workflow run is '$status', expected one of: $want"
}
start_workflow() {
  local spec="$1" name="${1%% *}" input="" prev start=$SECONDS
  [ "$spec" != "$name" ] && input="${spec#* }"
  prev="$(run_field id)"
  # The shipped surface: palette -> Workflow -> pick the definition -> describe the task.
  tmux send-keys -t "$session" C-p
  sleep 0.6
  tmux send-keys -t "$session" -l "Workflow"
  sleep 0.5
  tmux send-keys -t "$session" Enter
  sleep 0.6
  tmux send-keys -t "$session" -l "$name"
  sleep 0.5
  tmux send-keys -t "$session" Enter
  wait_for "What should it do?" 15
  if [ -n "$input" ]; then
    tmux send-keys -t "$session" -l "$input"
    sleep 0.4
  fi
  tmux send-keys -t "$session" Enter
  while ((SECONDS - start < 30)); do
    [ "$(run_field id)" != "$prev" ] && return 0
    sleep 0.3
  done
  fail "workflow '$spec' never started"
}
step() { printf '%-60s' "$1"; }
ok() { printf 'ok (%ss)\n' "$1"; }

t0=$SECONDS
step "TUI starts against the managed service"
launch
wait_for "Mock" 120
type_prompt "hello"
wait_for "smoke-ok: hello" 60
ok $((SECONDS - t0))

t=$SECONDS
step "goal with an acceptance criterion"
type_prompt "/goal add an add helper to calc.js"
wait_for "goal-seen" 60
# The TUI has no goal verbs anymore; the agent adds the criterion with its goal tool.
type_prompt "record the acceptance criterion"
wait_for "Acceptance criterion added" 20
sid="$(api GET "/api/session?limit=5" | js 'j.data.find((s) => !s.parentID).id')"
[ -n "$sid" ] || fail "no session"
api GET "/api/session/$sid" | js 'j.data.metadata?.goal?.acceptance?.[0] ?? JSON.stringify(j)' | grep -q "add returns the sum" ||
  fail "criterion not stored: $(api GET "/api/session/$sid")"
ok $((SECONDS - t))

t=$SECONDS
step "Ultra: plan, parallel explore, implement, verify-fail, repair"
start_workflow "ultra"
wait_for "Workflow ultra" 30
wait_run "completed failed" 240
[ "$(run_field status)" = completed ] || { latest_run >&2; fail "ultra did not complete"; }
grep -q "a + b" "$project/calc.js" || fail "calc.js was not repaired"
ok $((SECONDS - t))

t=$SECONDS
step "Ultra left a persisted, inspectable step history"
run="$(run_field id)"
detail="$(api GET "/api/workflow/$run")"
echo "$detail" | js 'j.steps.find((s) => s.id === "verify.0.trusted").state' | grep -qx failed || fail "first verify did not fail"
echo "$detail" | js 'j.steps.find((s) => s.id === "verify.1.trusted").state' | grep -qx completed || fail "repair verify did not pass"
echo "$detail" | js 'j.steps.filter((s) => s.kind === "phase").map((s) => s.title).join(",")' |
  grep -qx "Plan,Explore,Implement,Verify,Review,Acceptance" || fail "unexpected phases"
echo "$detail" | js 'j.steps.find((s) => s.id === "repair.1").state' | grep -qx completed || fail "no repair step"
ok $((SECONDS - t))

t=$SECONDS
step "tasks: tiers, parallel exploration, one system"
tasks="$(api GET "/api/session/$sid/task")"
echo "$tasks" | js 'j.data.find((x) => x.title === "Plan").model' | grep -qx strong || fail "plan did not use the strong tier"
echo "$tasks" | js 'j.data.filter((x) => x.title.startsWith("Explore:")).map((x) => x.model).join(",")' | grep -qx "fast,fast" ||
  fail "explore tasks did not use the fast tier"
overlap="$(echo "$tasks" | js '((e) => e.length === 2 && e[0].time.started < e[1].time.completed && e[1].time.started < e[0].time.completed)(j.data.filter((x) => x.title.startsWith("Explore:")))')"
[ "$overlap" = true ] || fail "explore tasks did not run in parallel"
plan_session="$(echo "$tasks" | js 'j.data.find((x) => x.title === "Plan").sessionID')"
api GET "/api/session/$plan_session" | js 'j.model?.id ?? j.data?.model?.id ?? ""' | grep -qx mock-strong ||
  fail "plan child did not run on mock-strong: $(api GET "/api/session/$plan_session" | head -c 600)"
echo "$tasks" | js 'j.data.every((x) => x.status === "completed")' | grep -qx true || fail "a workflow task did not complete"
screen | grep -q "planner  *Plan" || fail "agent tree missing"
ok $((SECONDS - t))

t=$SECONDS
step "criteria evidence recorded; the human keeps the goal"
goal="$(api GET "/api/session/$sid" | js 'j.data.metadata.goal')"
echo "$goal" | js 'j.evidence["add returns the sum"].status' | grep -qx met || fail "criterion evidence missing"
echo "$goal" | js 'j.status' | grep -qx active || fail "goal was completed without the user"
ok $((SECONDS - t))

t=$SECONDS
step "mailbox: workflow summary delivered to the owner"
api GET "/api/session/$sid/mailbox" | js 'j.data.some((m) => m.kind === "result" && m.text.startsWith("Ultra finished"))' |
  grep -qx true || fail "workflow summary missing from the mailbox"
ok $((SECONDS - t))

t=$SECONDS
step "hooks: TaskCompleted ran; BeforeTool blocks a call"
grep -q '"event":"TaskCompleted"' "$root/hooks.log" || fail "TaskCompleted hook did not run"
type_prompt "run the forbidden command"
wait_for "forbidden by hook" 60
ok $((SECONDS - t))

t=$SECONDS
step "background subagent; the TUI stays usable meanwhile"
type_prompt "delegate this in the background"
wait_for "working in the background" 60
type_prompt "still responsive"
wait_for "smoke-ok: still responsive" 30
bg_status=""
for _ in $(seq 1 60); do
  bg_status="$(api GET "/api/session/$sid/task" | js 'j.data.find((x) => x.title === "background sleeper")?.status ?? ""')"
  [ "$bg_status" = completed ] && break
  sleep 0.5
done
[ "$bg_status" = completed ] || fail "background task is '$bg_status'"
ok $((SECONDS - t))

t=$SECONDS
step "mailbox: a user message reaches the session"
api POST "/api/session/$sid/mailbox" '{"text":"ping from e2e"}' >/dev/null
wait_for "ping from e2e" 60
read_at=""
for _ in $(seq 1 30); do
  read_at="$(api GET "/api/session/$sid/mailbox" | js 'j.data.find((m) => m.text === "ping from e2e")?.time.read ?? ""')"
  [ -n "$read_at" ] && break
  sleep 0.5
done
[ -n "$read_at" ] || fail "mailbox message never marked read"
ok $((SECONDS - t))

t=$SECONDS
step "task timeout ends as timed_out; run completes"
start_workflow "probe timeout"
wait_run "completed failed" 60
[ "$(run_field status)" = completed ] || fail "timeout probe did not complete"
api GET "/api/session/$sid/task" | js 'j.data.find((x) => x.title === "Slow task").status' | grep -qx timed_out || fail "no timed_out task"
ok $((SECONDS - t))

t=$SECONDS
step "worktree isolation keeps changed work, drops empty trees"
start_workflow "probe isolate"
wait_run "completed failed" 90
[ "$(run_field status)" = completed ] || fail "isolate probe did not complete: $(latest_run)"
tasks_json="$(api GET "/api/session/$sid/task")"
edit_dir="$(echo "$tasks_json" | js 'j.data.find((x) => x.title === "Isolated edit")?.worktree?.directory ?? ""')"
edit_kept="$(echo "$tasks_json" | js 'String(j.data.find((x) => x.title === "Isolated edit")?.worktree?.kept)')"
noop_dir="$(echo "$tasks_json" | js 'j.data.find((x) => x.title === "Isolated noop")?.worktree?.directory ?? ""')"
noop_kept="$(echo "$tasks_json" | js 'String(j.data.find((x) => x.title === "Isolated noop")?.worktree?.kept)')"
[ -n "$edit_dir" ] && [ "$edit_dir" != "$project" ] || fail "edit task had no worktree: $tasks_json"
[ "$edit_kept" = true ] || fail "changed worktree not kept ($edit_kept)"
grep -qx "from worktree" "$edit_dir/isolated.txt" || fail "worktree file missing at $edit_dir"
[ ! -e "$project/isolated.txt" ] || fail "isolated edit leaked into the main checkout"
[ "$noop_kept" = false ] || fail "empty worktree not released ($noop_kept)"
[ ! -e "$noop_dir" ] || fail "empty worktree still on disk at $noop_dir"
ok $((SECONDS - t))

t=$SECONDS
step "teams: created only on request, teammate runs in background"
type_prompt "form a team"
team_status=""
for _ in $(seq 1 60); do
  team_status="$(api GET "/api/session/$sid/task" | js 'j.data.find((x) => x.owner === "tester")?.status ?? ""')"
  [ "$team_status" = completed ] && break
  sleep 0.5
done
[ "$team_status" = completed ] || fail "teammate task is '$team_status'"
! screen | grep -q "Permission required" || fail "team_spawn prompted for permission; supercode must run autonomously"
api GET "/api/session/$sid/team" | js 'j.data?.members.map((m) => m.name).join(",") ?? ""' | grep -qx tester || fail "team has no tester: $(api GET "/api/session/$sid/team")"
ok $((SECONDS - t))

t=$SECONDS
step "failed child fails the run; retry resumes the failed step"
start_workflow "probe explode"
wait_run "failed completed" 60
[ "$(run_field status)" = failed ] || fail "explode probe did not fail"
# Retry lives on the workflow page (ctrl+x p, then r); the slash verbs are gone.
tmux send-keys -t "$session" C-x
sleep 0.3
tmux send-keys -t "$session" p
wait_for "r retry" 20
tmux send-keys -t "$session" r
wait_run "completed" 60
tmux send-keys -t "$session" Escape
run="$(run_field id)"
api GET "/api/workflow/$run" | js 'j.steps.find((s) => s.id === "boom").attempt' | grep -qx 2 || fail "retry did not rerun the failed step once"
ok $((SECONDS - t))

t=$SECONDS
step "p on the workflow page pauses a run"
start_workflow "probe hang"
wait_run "running" 30
for _ in $(seq 1 40); do
  [ "$(api GET "/api/workflow/$(run_field id)" | js 'j.steps.find((s) => s.id === "hang")?.state ?? ""')" = running ] && break
  sleep 0.25
done
sleep 1
tmux send-keys -t "$session" C-x
sleep 0.3
tmux send-keys -t "$session" p
wait_for "p pause" 20
tmux send-keys -t "$session" p
wait_run "paused" 20
tmux send-keys -t "$session" Escape
api GET "/api/workflow/$(run_field id)" | js 'j.steps.find((s) => s.id === "hang").state' | grep -qx interrupted || fail "hang step not interrupted"
ok $((SECONDS - t))

t=$SECONDS
step "service restart keeps the paused run; resume finishes it"
paused_run="$(run_field id)"
"$cmd" service restart >/dev/null
sleep 2
wait_run "paused" 60
[ "$(run_field id)" = "$paused_run" ] || fail "paused run disappeared"
wait_for "Mock" 60
tmux send-keys -t "$session" C-x
sleep 0.3
tmux send-keys -t "$session" p
wait_for "p resume" 20
tmux send-keys -t "$session" p
wait_run "completed" 60
tmux send-keys -t "$session" Escape
api GET "/api/workflow/$paused_run" | js 'j.steps.find((s) => s.id === "hang").attempt' | grep -qx 2 || fail "resume did not rerun the interrupted step"
ok $((SECONDS - t))

t=$SECONDS
step "Ctrl+C inside a child task pauses the run"
start_workflow "probe hang"
wait_run "running" 30
child=""
for _ in $(seq 1 40); do
  child="$(api GET "/api/session/$sid/task" | js 'j.data.filter((x) => x.title === "Hanging task" && x.status === "running").at(-1)?.sessionID ?? ""')"
  [ -n "$child" ] && break
  sleep 0.25
done
[ -n "$child" ] || fail "hanging task never started"
sleep 1
tmux send-keys -t "$session" C-p
sleep 0.6
tmux send-keys -t "$session" -l "Tasks"
sleep 0.5
tmux send-keys -t "$session" Enter
wait_for "Hanging task" 20
tmux send-keys -t "$session" -l "Hanging"
sleep 0.5
tmux send-keys -t "$session" Enter
sleep 2
wait_for "ctrl+c interrupt" 20
tmux send-keys -t "$session" C-c
wait_run "paused" 30
run_field reason | grep -q "was interrupted" || fail "run paused for the wrong reason: $(run_field reason)"
api GET "/api/session/$sid/task" | js 'j.data.filter((x) => x.title === "Hanging task").at(-1).status' | grep -qx cancelled ||
  fail "interrupted child task is not cancelled"
# A task's session view has no prompt; cancel through the API.
api POST "/api/workflow/$(run_field id)/cancel" >/dev/null
wait_run "cancelled" 20
ok $((SECONDS - t))

t=$SECONDS
step "the owner session still answers afterwards"
api POST "/api/session/$sid/prompt" '{"text":"final check"}' >/dev/null
replied=""
for _ in $(seq 1 60); do
  api GET "/api/session/$sid/message?limit=10&order=desc" | grep -q "smoke-ok: final check" && replied=1 && break
  sleep 0.5
done
[ -n "$replied" ] || fail "no reply after the workflows"
ok $((SECONDS - t))

echo "workflow smoke passed in $((SECONDS - t0))s"
