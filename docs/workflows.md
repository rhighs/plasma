# Workflows, tasks, mailbox, hooks

Multi-step work in plasma runs as **workflows**: small TypeScript scripts the server executes step by step, persisting every step so a run survives Esc, restarts and failures. Everything a workflow, the subagent tool or a teammate starts is a **task**; sessions talk through a durable **mailbox**; configured **hooks** run shell commands on lifecycle events.

## Using workflows in the TUI

The Rust TUI controls workflows from four places: the live line above the input rule, the workflows overlay, the progress view and the launch dialog. Every key below is listed in the [cheatsheet](cheatsheet.md#workflow-surfaces). The keys marked rebindable have a `workflow.*` keybind id.

- `ctrl+c` interrupts the running turn of the active session. `esc` only goes back: in a child session it returns to the parent and does not interrupt anything. To pause a run, press `p` in the progress view.
- **Resume** replays finished steps from the journal and runs the interrupted step again.
- Runs are stored in SQLite. A server restart marks running runs paused. Resume them with `p` in the progress view.

### The live line

While the active session has a live run, one line sits above the input rule (`crates/plasma-tui/src/workflow/line.rs`):

```text
ultra · implement · 4/9 agents · ━━━──── 44% · 1m12s · $0.31
```

From left to right: the workflow name, the current phase in its phase colour, finished and total agents, a 7-cell bar, the percentage, the elapsed time and the run's cost. The cost is shown only when it is above zero. Two states replace the elapsed time:

- **Waiting.** A waiting run shows `waiting · resumes in 2m`.
- **Large run.** When the projection reaches 25 agents or 1.5M tokens, the line shows `large run · 31 agents · ~1.8M tokens` in the waiting colour. The server computes the projection. The thresholds are client settings: set `workflow.large_run.agents` and `workflow.large_run.tokens` in `cli.json` to change them.

The line needs a viewport taller than 9 rows. On a shorter terminal it is hidden, and `ctrl+w` still opens the run.

### The workflows overlay

`ctrl+w` (`workflow.list`) or `/workflows` opens the workflows overlay. It lists every run the client has seen across sessions, newest write first. Each run row shows the session, finished and total agents, the phase count, `resumes in …` for a waiting run, the cost and the last activity. Below the runs, it lists the workflow definitions the active session can launch: built-in, project, personal and dynamic, with their phase counts and descriptions.

- `enter` on a run opens its progress view. `enter` on a definition starts a launch (see [Launch approval](#launch-approval)).
- Type to filter, `esc` to close. Every letter goes to the filter, so a run is never stopped from the list: open it and press `s` in the progress view. `/approvals` opens the saved approvals.

### The progress view

The progress view is a stack of three levels: the phase table, the agents of one phase, and one agent's detail. Only the top level receives keys. The header repeats the live line's facts. The second line shows the active filter.

| Key | Action |
|---|---|
| `↑` `↓`, `k` `j` | Select a phase or an agent; the rows scroll so the selection stays visible. On the agent detail, scroll it. |
| `pgup` / `pgdn` | Move the selection five rows. On the agent detail, scroll ten rows. |
| `enter` | Drill down: phase, then agent detail. On the agent detail, return to its phase. |
| `esc` | Back one level, then out of the view. |
| `p` (`workflow.pause`) | Pause the run. On a paused or waiting run, resume it. |
| `s` (`workflow.stop`) | Stop the run. |
| `r` (`workflow.restart`) | Restart the selected agent as a new attempt. The server rejects late results from the old attempt and asks its permissions again. |
| `w` (`workflow.save`) | Open the save dialog. |
| `f` (`workflow.filter`) | Cycle the filter: `all`, `running` (running or ready), `waiting` (waiting or blocked), `failed` (failed, timed out or interrupted), `done`. The selected row stays selected when the filter keeps it. A phase stays visible while any of its agents match. |
| `a` (`workflow.approvals`) | Saved approvals. |

An agent row shows its state word, the attempt, its tokens, a waiting time and the elapsed time:

- **Attempt.** `attempt 2` comes from the workflow step. The client does not invent attempt history.
- **Stalled.** `attempt 2 (stalled)` means the server marked the task stalled when it read the task.
- **Waiting.** `resumes in 45s` comes from the task's `waiting_until`.

On a narrow terminal, a row drops these columns in that order, from elapsed time to waiting time, before its title clips. The agent detail adds the cost, the phase, a failure reason, the agent's recent tool calls (read from its child session when the detail opens) and its own tasks. Its footer lists `r restart · w save · esc back`.

The TUI has no key that retries a whole failed run.

### The save dialog

`w` opens the save dialog for the run in view. Type a name: letters, digits, `.`, `_` and `-`, starting with a letter or a digit. `tab` switches the scope:

| Scope | Directory |
|---|---|
| project | `<project>/.plasma/workflows/` |
| personal | `$PLASMA_CONFIG_DIR/workflows/`, else `$XDG_CONFIG_HOME/plasma/workflows/`, else `~/.config/plasma/workflows/` |

The file is `<name>.ts`, or `<name>.design.json` when the run came from a design file. `enter` saves and `esc` goes back. The server picks the destination and copies the file. It refuses to write through a symlink (the target is opened with `O_NOFOLLOW`), and the dialog shows its error, which names the path.

### Launch approval

Launching a definition from the overlay asks for consent before the run starts. The client reads the script through the server (`workflow.definition.source`), from the file the run would load, so the dialog shows the bytes the consent covers, also against a remote server. The dialog shows the workflow, the project, the declared phases, the start of the script and its digest. The digest is the SHA-256 of the script. The start request carries it, and the server refuses to start a workflow whose file no longer has that digest, so a file edited after the dialog opened, or after an `always` answer, is not run. The digest covers the script file only, not modules it imports. A script the server could not read cannot be approved.

| Key | Answer |
|---|---|
| `o` | Once: start the run and save nothing. |
| `a` | Always: start the run and save the approval. |
| `d` | Deny: start nothing. A `launch of <name> denied` notice is added. |
| `esc` | Back, without an answer. |

An `always` answer is saved in the client's `state.json` (mode 0600, under `$XDG_STATE_HOME/plasma/`) as project → workflow → script digest. The next launch of the same workflow in the same project starts without the dialog, while the digest still matches. If the script changes, the digest changes and the dialog opens again. Approvals saved by an earlier client, which used a 64-bit digest, never match and ask again. A built-in that has no script file gets a digest of its definition. `/approvals`, or `a` in the workflow surfaces, lists the saved approvals for the current project. `x` or `d` revokes one. See [settings](settings.md#statejson).

Only launches from the TUI ask for consent. A workflow that the agent starts through its workflow tool runs without this dialog.

## Ultracode

`ultracode` moves the orchestration into a script. If a prompt contains the keyword, the agent writes a workflow for that task and starts it, instead of working through the task inline.

- A run the agent wrote itself is **dynamic**. The server stores its script with the run, and the progress view lists the phases declared in its `meta` before they run.
- To keep a run's script, press `s` in the workflow view (see [The save dialog](#the-save-dialog)). Script workflows save as `.plasma/workflows/<name>.js` and never replace an existing file unless you confirm. After the save, the workflow is listed with the other definitions.
- `workflow.size` (default `medium`) tells the authoring model how many agents to aim for: `small` under 5, `medium` under 15, `large` under 50, `unrestricted` no advice. It is advice, not a cap.
- A session-wide ultracode mode is stored in the session metadata `ultracode`. `/ultracode` toggles it, and `/ultracode on` or `/ultracode off` sets it.

## Ultra

The built-in `ultra` workflow runs: plan → explore (parallel, fast tier) → implement → verify (up to 3 repairs) → review → fix → acceptance check → complete. Small tasks skip explore and review. Launch it from the workflows overlay, where it is listed as a built-in definition.

- Tiny requests (the planner says `small`) run as one implementation task plus verification.
- Verification uses the `workflow.verify` commands. Without them, Ultra asks the planner for commands and runs them only through your shell permission rules.
- Acceptance criteria live on the session goal, which the agent's `goal` tool manages. Ultra records evidence for each criterion. When all are met, the agent can end its completion reply with `GOAL COMPLETE` to close the goal, or call `goal` with `complete`.

## Writing a workflow

Put a file in `.plasma/workflows/<name>.ts` (project) or `~/.config/plasma/workflows/<name>.ts` (global). Project files override global ones, which override built-ins, by name. A file may export `{ description, run }` (below), `workflow(name, fn)`, a bare default function, or a `meta` export with a default function — the shape an authored dynamic workflow uses:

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
      ctx.task({ title: `Refute ${index}`, prompt: `Try to refute these findings: ${JSON.stringify(result.data)}` }),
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
      () => ctx.task({ title: "Review diff", prompt: "Review the change.", model: "strong" }),
      () => ctx.task({ title: "Check docs", prompt: "Do docs need updating?", model: "fast" }),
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
- **Worktree isolation.** `isolation: "worktree"` (and automatically for concurrent writing workflow tasks) runs the task in its own git worktree. When the task ends, a worktree with no changes and no commits is removed; any other worktree is kept, on a `plasma/<task>` branch when it has commits, and its path is reported. plasma never deletes a worktree that has changes.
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
