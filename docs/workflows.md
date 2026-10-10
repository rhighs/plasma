# Workflows, tasks, mailbox, hooks

Multi-step work in supercode runs as **workflows**: small TypeScript scripts the server executes step by step, persisting every step so a run survives Esc, restarts and failures. Everything a workflow, the subagent tool or a teammate starts is a **task**; sessions talk through a durable **mailbox**; configured **hooks** run shell commands on lifecycle events.

## Using workflows

Start a workflow from the command palette (`ctrl+p` → Workflow), or run one by name when a run already exists in the session. While a run is active, the workflow page and its keybinds control it.

- **Ctrl+C** interrupts the current running session. **Esc** remains back/close: inside a child session it returns to the parent without interrupting it. Press `p` on the workflow page to pause a run explicitly.
- **Resume** replays finished steps from the journal and re-runs the interrupted step. **Retry** re-runs a failed run from its failed step; earlier steps are not repeated.
- Runs are stored in SQLite. A server restart marks running runs paused; resume from the workflow page.
- The sidebar shows the current run, its phase, and a task tree (active tasks plus the last five finished). Click a task to open its session.
- The workflow page (`ctrl+x p`, or the run line above the prompt) shows the phases on the left and the selected phase's agents on the right, with model, tokens and elapsed time. `p` pauses, `r` retries, `x` stops, `s` saves a dynamic run's script, and `enter` opens the selected agent's session.

## Workflow panel

The optional panel projects the session's live run into a compact tree beside the chat. Open it with the palette command **Workflow panel** (`ctrl+x shift+w`). Nothing changes until it is enabled: the default chat experience stays as-is, and the preference (on or off) is remembered locally across sessions and restarts.

- Wide terminals show the panel in the right pane, user-resizable like the terminal and sidebar; the transcript keeps its minimum width. Narrow terminals render the panel full-width; `esc` returns to the chat.
- The tree lists the runtime's own steps: declared and reached phases, tasks, shell commands, verifications, approvals and criteria. Each row shows the authoritative state word (`running`, `waiting`, `blocked`, `done`, `failed`, `cancelled`, `interrupted`), the owner, the attempt when it is not the first, and elapsed time. `space` collapses a group, `enter` opens the session behind a task row.
- Freshness is stated, not implied: the header shows when the runtime last wrote state (`updated 2s ago`), and while the client is reconnecting it says so. A missed connection is never shown as worker failure. Running rows whose state has not moved for a while get a labelled `no update` heuristic in the selected row's detail; it is not a verdict.
- The panel is read-only. Pause, retry and cancel stay on the workflow page (`ctrl+x p`). The runtime models no future steps beyond declared phases, no per-attempt history beyond the current attempt counter, and no required/optional node flags, so the panel does not invent them.

## Ultracode

`ultracode` is the switch that moves the orchestration into a script. Include the keyword in a prompt and the agent writes a workflow for that task and starts it instead of working through it inline. `/ultracode` (or `/effort ultracode`) turns the mode on for the whole session, so every substantive task is planned as a workflow; `/ultracode off` and `/effort high` turn it off. The mode is session-only, and the footer shows an `ultracode` badge while it is on.

- A run the agent wrote itself is **dynamic**: its script is stored with the run and the workflow page lists the phases declared in its `meta` before they run.
- Press `s` on the workflow page to keep a run's script. It is written to `.supercode/workflows/<name>.ts` in the project (or `~/.config/supercode/workflows/<name>.ts` with the global scope) and can then be started by name like any other workflow. The workflow tool's `save` action does the same from the agent side.
- `workflow.size` (default `medium`) tells the authoring model how many agents to aim for: `small` under 5, `medium` under 15, `large` under 50, `unrestricted` no advice. It is advice, not a cap.

## Ultra

The built-in `ultra` workflow (start it from the command palette) runs: plan (read-only `planner` agent) → explore (parallel, fast tier) → implement → verify (up to 3 repairs) → review (read-only `review` agent) → fix → acceptance check → complete. Small tasks skip explore and review.

- Tiny requests (the planner says `small`) run as one implementation task plus verification.
- Verification uses `workflow.verify` commands. Without them, Ultra asks the planner for commands and runs them only through your shell permission rules.
- Acceptance criteria live on the session goal, managed through the agent's `goal` tool. Ultra records evidence per criterion; once all are met, the agent can end its completion reply with `GOAL COMPLETE` to close the goal, or call `goal` with `complete`.

## Writing a workflow

Put a file in `.supercode/workflows/<name>.ts` (project) or `~/.config/supercode/workflows/<name>.ts` (global). Project files override global ones, which override built-ins, by name. A file may export `{ description, run }` (below), `workflow(name, fn)`, a bare default function, or a `meta` export with a default function — the shape an authored dynamic workflow uses:

```ts
export const meta = {
  name: "audit-auth",
  description: "Audit authentication and verify every finding",
  phases: [{ title: "Map" }, { title: "Verify" }],
}

export default async (ctx) => {
  ctx.phase("Map")
  const found = await ctx.pipeline(routes, (route, item) =>
    ctx.task({
      title: `Audit ${item}`,
      prompt: `Audit ${item} for missing authentication. Cite file:line.`,
      schema: {
        type: "object",
        required: ["findings"],
        properties: { findings: { type: "array", items: { type: "string" } } },
      },
    }),
  )
  ctx.phase("Verify")
  const checked = await ctx.parallel(
    found.map((result, index) => () =>
      ctx.task({ title: `Refute ${index}`, prompt: `Try to refute these findings: ${JSON.stringify(result.data)}`, agent: "review" }),
    ),
  )
  return { found, checked }
}
```

Declared phases are created as pending steps when the run starts, so the UI shows the whole plan up front; a matching `ctx.phase(title)` consumes the declared step. The script runs on the server with no shell or filesystem access of its own — agents do the work.

A longer form without `meta`:

```ts
export default {
  description: "Fix failing tests, then review",
  async run(ctx) {
    ctx.phase("Fix")
    const fix = await ctx.task({ title: "Fix tests", prompt: `Make the tests pass. ${ctx.input}` })
    const check = await ctx.verify({ commands: ctx.verifyCommands })
    if (!check.ok) return ctx.fail(check.checks.find((c) => !c.ok)?.output ?? "verification failed")
    const [a, b] = await ctx.parallel([
      () => ctx.task({ title: "Review diff", prompt: "Review the change.", agent: "review", model: "strong" }),
      () => ctx.task({ title: "Check docs", prompt: "Do docs need updating?", agent: "planner", model: "fast" }),
    ])
    if (!(await ctx.approve({ title: "Ship it?", message: a.text }))) return ctx.fail("not approved")
    await ctx.message("owner", `Done: ${fix.text}`)
    return { review: a.text, docs: b.text }
  },
}
```

`ctx` API:

| Call | What it does |
|---|---|
| `task({ title, prompt, agent?, model?, json?, schema?, continue?, isolation?, timeout?, optional?, id? })` | Runs a child session as a task. `model` accepts a tier (`fast`/`standard`/`strong`) or `provider/model`. `json` parses a JSON reply into `result.data`; `schema` (JSON Schema) validates the reply and retries with a correction until it matches. `optional` returns failures instead of failing the run. `continue` resumes a previous task's session. |
| `parallel([...fns])` | Runs branches concurrently, at most `workflow.max_parallel` at a time, and returns results in input order. |
| `pipeline(items, ...stages)` | Streams items through stages with no barrier between stages; each stage gets `(previous, item, index)`. Prefer it over `parallel` for per-item fan-out. |
| `shell(command, opts?)` | Runs a command in the project; never throws. |
| `verify({ commands, proposed? })` | Runs gate commands; `proposed: true` routes model-suggested commands through shell permissions. |
| `approve({ title, message })` | Asks you; the run waits (status `waiting`). |
| `criterion({ text, status, evidence })` | Records evidence against a goal acceptance criterion. |
| `message(to, text)` | Durable message; `to` is `"owner"` or a session ID. |
| `step(id, fn)` | Runs arbitrary code once and replays its JSON result on resume. |
| `phase(title)`, `log(text)`, `fail(reason)` | Progress, logging, failing the run. |

Steps are keyed by `id` (or by position within their scope). A step whose input changed re-runs; a completed step with the same input replays. Retries are bounded: each failed or interrupted step re-runs with its attempt count incremented, and a run may start at most `workflow.max_tasks` tasks.

## Tasks

A task has one of the statuses `pending`, `blocked`, `ready`, `running`, `waiting`, `completed`, `failed`, `cancelled`, `timed_out`. Subagents (foreground and background), workflow tasks and teammates are all tasks, owned by the server and listed by `GET /api/session/:id/task`.

- **Background.** The subagent tool's `background: true` returns immediately; the parent is notified through the mailbox when the task finishes.
- **Worktree isolation.** `isolation: "worktree"` (and automatically for concurrent writing workflow tasks) runs the task in its own git worktree. When the task ends, a worktree with no changes and no commits is removed; any other worktree is kept, on a `supercode/<task>` branch when it has commits, and its path is reported. supercode never deletes a worktree that has changes.
- **Teams.** A team exists only when you ask for one: the `team_spawn` tool (permission `team`, runs without a prompt; add a deny rule to block it) adds a named background teammate. Teammates share the `tasklist` tool and reach each other by name with `message`.

## Mailbox

Messages (`message`, `request`, `result`, `event`) are rows in SQLite with a `read` time. A message to an idle session is delivered as a synthetic prompt; it is marked read when delivered. `POST /api/session/:id/mailbox` sends one as the user.

## Hooks

```jsonc
{
  "hooks": {
    "BeforeTool": [{ "matcher": "shell", "command": "./scripts/guard.sh" }],
    "TaskCompleted": [{ "command": "notify-send 'task done'" }]
  }
}
```

Events: `WorkflowStart`, `WorkflowStop`, `TaskCreated`, `TaskStarted`, `TaskCompleted`, `TaskFailed`, `BeforeTool`, `AfterTool`, `ToolFailed`, `BeforeModel`, `AfterModel`, `BeforeCompact`, `AfterCompact`, `AgentIdle`. The command gets the event as JSON on stdin. Exit 0 continues (stdout may be `{"decision":"block","reason":"…"}` or add `context`); exit 2 blocks with stderr as the reason; other exits are reported and ignored. `timeout` defaults to 30 s.

## Configuration

| Key | Default | Meaning |
|---|---|---|
| `workflow.verify` | none | Gate commands (tests, typecheck, lint). |
| `workflow.max_parallel` | 3 | Concurrent tasks per run. |
| `workflow.max_tasks` | 40 | Tasks per run, retries included. |
| `workflow.size` | `medium` | Agent-count advice for authored workflows: small under 5, medium under 15, large under 50, unrestricted none. |
| `model_tiers.fast` / `.standard` / `.strong` | session model | Models for tier names. |
| `goal.auto_continue` | true | Automatic "keep going" prompts while a goal is active; set to `false` to disable. |
| `goal.auto_complete` | false | Complete the goal as soon as every criterion is met, without a completion claim. |
| `hooks` | none | See above. |
