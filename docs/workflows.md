# Workflows and tasks

Multi-step work runs as **workflows**: JavaScript scripts that `plasma` runs on embedded QuickJS, with Plasma's `agent`, `parallel`, `pipeline` and `phase` API. Every `agent()` call is a subagent task and a journal entry, so a run survives interrupts, pauses and restarts. Everything a workflow or the `agent` tool starts is a **task**.

## Using workflows in the TUI

The Rust TUI controls workflows from four places: the live line above the input rule, the workflows overlay, the progress view and the launch dialog. Every key below is listed in the [cheatsheet](cheatsheet.md#workflow-surfaces). The keys marked rebindable have a `workflow.*` keybind id.

- `esc` interrupts the running turn of the active session; an open popup or overlay closes first. In a child session opened from its parent, `esc` returns to the parent, running or idle; `/interrupt` stops the child. `ctrl+c` clears the prompt without interrupting. To pause a run, press `p` in the progress view.
- **Resume** replays finished steps from the journal and runs the interrupted step again.
- Runs are stored in SQLite. A server restart marks running runs paused. Resume them with `p` in the progress view.

### The live line

While the active session has a live run, one line sits above the input rule (`crates/plasma-tui/src/workflow/line.rs`):

```text
ultra · implement · 4/9 agents · ━━━──── 44% · 1m12s · $0.31
```

From left to right: the workflow name, the current phase in its phase colour, finished and total agents, a 7-cell bar, the percentage, the elapsed time and the run's cost. The cost is shown only when it is above zero. Two states replace the elapsed time:

- **Waiting.** A waiting run shows `waiting · resumes in 2m`.
- **Large run.** When the projection reaches 25 agents or 1.5M tokens, the line shows `large run · 31 agents · ~1.8M tokens` in the waiting colour. The server computes the projection. The thresholds are client settings: set `agents` and `tokens` under `[tui.workflow.large_run]` to change them.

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
| `s` (`workflow.stop`) | Stop the run. Below the phase list, skip the selected running agent instead (`workflow.skip`): its `agent()` call returns null, the script and other agents go on, and resuming never reruns it. |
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

`w` opens the save dialog for the run in view. Type a name of 1–80 ASCII letters, digits, underscores or hyphens, starting with a letter or digit. `tab` switches the scope:

| Scope | Directory |
|---|---|
| project | `<project>/.plasma/workflows/` |
| personal | `~/.plasma/workflows/` |

Press `enter` to save the run's script without overwriting an existing file. The TUI refreshes its definitions after saving; launch the saved workflow from the overlay or with `/<name>`.

### Launch approval

Launching a definition from the overlay asks for consent before the run starts. The client reads the script through the server (`workflow.definition.source`), from the file the run would load, so the dialog shows the bytes the consent covers, also against a remote server. The dialog shows the workflow, the project, the declared phases, the start of the script and its digest. The digest is the SHA-256 of the script. The start request carries it, and the server refuses to start a workflow whose file no longer has that digest, so a file edited after the dialog opened, or after an `always` answer, is not run. The digest covers the script file only, not modules it imports. A script the server could not read cannot be approved.

| Key | Answer |
|---|---|
| `o` | Once: start the run and save nothing. |
| `a` | Always: start the run and save the approval. |
| `d` | Deny: start nothing. A `launch of <name> denied` notice is added. |
| `esc` | Back, without an answer. |

An `always` answer is saved in the client's `state.toml` (mode 0600, under `$XDG_STATE_HOME/plasma/`) as project → workflow → script digest. The next launch of the same workflow in the same project starts without the dialog, while the digest still matches. If the script changes, the digest changes and the dialog opens again. Approvals saved by an earlier client, which used a 64-bit digest, never match and ask again. A built-in that has no script file gets a digest of its definition. `/approvals`, or `a` in the workflow surfaces, lists the saved approvals for the current project. `x` or `d` revokes one. See [settings](settings.md#statetoml).

Only definition launches from the TUI use this dialog. A run the model starts with the `workflow` tool asks through the permission system instead (see [Cascade](#cascade)).

## Cascade

The word `cascade` in a prompt, in any case and as a whole word (`Cascade this`, `cascade:`; not `cascading`), opts that turn in to model-written workflows. There is no session mode and no setting: the next prompt without the word is an ordinary turn. The kernel records the opt-in on the queued prompt (`prompt.queued` carries `cascade: true`), so a restart replays the turn the same way. A prompt that opts in never steers a running turn; it queues and starts its own turn.

On an opted-in turn, and only then:

- The kernel adds one short synthetic note before the first request: the user opted into multi-agent orchestration, use the `workflow` tool when the task benefits, load the `cascade` skill before writing a script, and state the expected size (agents, rough duration) in one line before launching. The base system prompt does not change.
- The model is offered the `workflow` tool, and the `skill` tool lists the built-in `cascade` skill, the authoring reference for the script API, determinism and resume, `pipeline` against `parallel`, schemas, adversarial verify passes and self-contained child prompts. Any other turn has neither tool entry, so its request is byte-identical to a build without the feature.

`workflow` takes `script` (inline JavaScript), `script_path` (a file, relative to the session directory) or `name` (a saved or built-in definition, resolved as the overlay does); give exactly one. Optional `args` (any JSON) becomes the script's `args`, and `resume_from` (a run id of this session that is not running) opens the new run's journal with that run's finished `agent()` calls, so edited scripts replay what did not change and run the rest. An inline script is saved to `<data>/workflows/<session id>/<id>.js`; edit that file and launch it again with `script_path`. `meta` is validated as for any definition (a pure literal with `name`, `description`, optional `phases` of `{title, detail}`), and an invalid one fails the call before anything starts.

The call returns at once with `run_id`, `script_path`, `name` and `phases`. The run is an ordinary run: it shows in the live line, the overlay and the progress view, and pause, resume and stop work as usual. When it completes, fails or is cancelled, the parent session gets a task notification with the script's return value or the error, clipped as every notification is (see Task notifications in `architecture.md`).

Permission: a `workflow` call asks by default, with the subject `<meta.name>: <meta.description> (phases: ...) <path or inline or builtin> sha256:<12 hex of the script>`. A rule or an earlier approval therefore covers one script as it is: an edited relaunch or a changed definition has another hash and asks again. A rule can still match by name (`tool = "workflow"`, `pattern = "audit-auth:*"`). Yolo allows it as usual, and a deny rule still wins.

In the TUI the keyword draws as a rainbow, one hue per letter, in the composer and in the prompt row, by the same whole-word rule. The permission ask lays the subject out as rows: name, description, phases, path (or `inline`, `builtin`) and the hash. The `workflow` call's transcript row reads `workflow <name> <run id>`; a click on the row opens that run's progress view (the workflows overlay), `esc` returns; `ctrl+w` and `/workflows` open the same view, as transcript rows have no keyboard selection. The completion, failure, cancellation and pause notes render as one compact row, `cascade · <name> finished · 4/4 agents · $0.31`, with the result behind a click.

`script_path` is resolved against the session directory and must stay under it or under the session's save directory after links are followed. Anything else, a missing file included, fails with the one message `script_path is not allowed or not found`.

A run the tool launched keeps the opt-in for its notifications: the turn that its completion, failure, cancellation or a restart's pause starts is opted in too, without the keyword, so the model can relaunch or `resume_from`. Such a notification does not steer a running turn; it waits for it to end. The notification is derived from the run's own log, so a restart after the run ended but before the note was delivered still delivers it once, and a run a restart paused is announced as `paused` with its run id.

## Ultra

The built-in `ultra` workflow plans, explores in parallel, implements, verifies with repairs, reviews and fixes. Its child agents inherit the parent model rather than requesting unsupported model tiers (see [child model settings](#child-model-settings)).

## Writing a workflow

Put a file in `.plasma/workflows/<name>.js` of any layer: `~/.plasma` (global) or a `.plasma/` between `~` and the working directory. Inner files override outer ones, which override built-ins, by name. A `.ts` file loads only when it is plain JavaScript.

```js
export const meta = {
  name: "audit-auth",
  description: "Audit authentication and verify every finding",
  phases: [{ title: "Map", detail: "one agent per route" }, { title: "Verify" }],
}

phase("Map")
const found = await pipeline(args.routes ?? ["login", "logout"], (route) =>
  agent(`Audit ${route} for missing authentication. Cite file:line.`, {
    label: `audit ${route}`,
    schema: {
      type: "object",
      required: ["findings"],
      properties: { findings: { type: "array", items: { type: "string" } } },
    },
  }),
)
phase("Verify")
const checked = await parallel(
  found.map((f, i) => () => agent(`Try to refute these findings: ${JSON.stringify(f)}`, { label: `refute ${i}` })),
)
return { found, checked }
```

`meta` must be a pure literal; a phase's optional `detail` is shown with it. The globals:

| Call | What it does |
|---|---|
| `agent(prompt, opts?)` | Runs one subagent task and returns its final text, or the parsed JSON when `opts.schema` (an object JSON Schema) is given. Options: `label`, `phase`, `subagent_type`, `model`, `effort`, `isolation` (`"worktree"`, see below), `schema`. |
| `parallel([...thunks])` | Runs functions concurrently and returns their results in order. Pass functions, not promises. |
| `pipeline(items, ...stages)` | Streams each item through the stages with no barrier between stages; a stage gets `(previous, item, index)`, and `null` drops the item. |
| `phase(title)` | Marks the start of a phase; later `agent()` calls belong to it. |
| `args` | The input the run was started with. |
| `log(text)` | Adds a line to the run's log. |

`Math.random()` is unavailable, because it would break resume. Each `agent()` call is keyed by its order and a hash of its prompt and options: resume replays finished calls from the journal without running them again, pause takes effect at the next `agent()` call, retry re-runs only failed calls, and a run that was running when `plasma` stopped opens paused.

### Child model settings

For native child agents, `model` must be a configured `<cell>/<model>`, optionally
with a `#effort` suffix. Native model tiers (`strong`, `standard`, `fast`) have no
configured mapping and are rejected, not replaced by the parent model. If `model`
is omitted, the agent type's model default wins, then the parent session's model,
then the configured default. `effort` overrides the selected model's suffix for
that child only; it must be a reasoning level that model supports. Both must be
strings (`null` or leaving them out means unset); any other type rejects the
`agent()` call with the error "agent() option `model` must be a string". Invalid or
unsupported explicit model/effort choices fail before a child starts. The parent
session's settings do not change.

### Worktree isolation

`agent(prompt, { isolation: "worktree" })` runs the child in its own git worktree, so parallel agents that write code do not collide. The call creates a worktree on a new branch `plasma-<run>-<call>` from the HEAD of the repository holding the session's directory, under `<data>/worktrees/<run>/<call>`, and the child session works there (in the same subdirectory when the session started in one). Outside a git repository, in one without a commit, or when the session's subdirectory is missing at HEAD, the call fails with an error. Any other `isolation` value is rejected.

When the child completes with no changes and no commits beyond its base, the worktree and branch are removed. Otherwise they are kept (a child that fails or is cancelled after leaving changes reports the kept path and branch in its error), and the result says where: a text result gains a trailing `Worktree: <path> (branch <branch>)` line, and a `schema` result gains a `worktree: {path, branch}` field beside the reply. The journal stores that result, so resume and restart replay it without creating another worktree; a call interrupted mid-run reuses its worktree when it runs again. Deleting the session commits any uncommitted work in a kept worktree (untracked files included) as `wip: plasma workflow agent <call>` on its branch, removes the worktree directory, and keeps every branch with commits beyond its base; only a branch equal to its base is deleted. Find the kept branches with `git branch --list 'plasma-*'`, then merge or delete them yourself.

### Endurance host effects

`await endurance(operation, args)` is a workflow host call, not a model tool or an agent step. Superflow's `sf:squads` owns roles, dependency order, review gates and checkpoints; Plasma only runs the workflow and journals its host effects. The initial allowlist is:

| Operation | CLI command | Args |
|---|---|---|
| `squad_report` | `squad report` | Endurance report object, including a nonempty, stable `idempotency_key`. |
| `prompt_snapshot_put` | `prompt snapshot-put` | Only `{text: "the exact prompt"}`. Endurance deduplicates by content hash. |
| `agent_get_identity` | `agent get-identity` | `{}`. |

```js
const identity = await endurance("agent_get_identity", {})
const snapshot = await endurance("prompt_snapshot_put", { text: args.prompt })
await endurance("squad_report", {
  kind: "step_started",
  ticket: args.ticket,
  trace_id: args.trace,
  span_id: args.span,
  payload: { ...args.step, profile: snapshot.hash },
  idempotency_key: `${args.trace}:${args.span}:started`,
})
```

`assembly_report` remains a compatibility alias for saved workflows; it uses the same authenticated `squad report` command. These reports go through the automation API, not an agent-facing MCP reporting tool. Existing event identifiers are preserved.

The installed `endurance` executable must support `--input -` and `--json`. Plasma passes a fixed command, `--as agent --input - --json`, and JSON on stdin without a shell. Calling this API explicitly opts into CLI agent identity; there is no fallback to person identity. Authentication stays in the CLI, not the workflow or model. Plasma validates the operation and object boundary; Endurance validates report fields and authority. Other operations, including claims, heartbeats, releases, reviews, attachments and decisions, are explicitly unsupported in this slice.

Host effects have separate durable `workflow.effect.started`, `finished`, `failed` and `cancelled` events. Keys hash the operation and canonical args plus an occurrence number, independent of agent steps. Finished responses replay without a CLI call and do not add agents, tokens or model cost. Interrupted or failed reports may retry only with the same supplied idempotency key; snapshot retries rely on Endurance's content hash, and identity is a read. Keep keys unique per intended report and stable across resume. There is no distributed transaction: a remote write may finish before Plasma records its response, so Endurance's idempotency guarantee is required.

Pause drains in-flight host effects and stops before the next uncached effect; cancellation kills and waits for the CLI child. Calls have a 30-second timeout, 256 KiB JSON input limit, 1 MiB limit each for stdout and stderr, and a 1,000-call cap per execution. CLI failures return status rather than potentially sensitive diagnostic output. Arguments and successful responses are journaled locally, so do not include credentials. This is not an arbitrary shell or HTTP bridge. Host effects do not imply governed leases.

## Tasks

A task is a subagent run in a child session: from the `agent` tool, from a workflow's `agent()` call, or restarted by you. Its status is `pending` (queued behind `[agents] max_concurrent`, see `settings.md`), `running`, `waiting`, `completed`, `failed` or `cancelled`.

- **Foreground.** The `agent` tool waits up to 2 s for the child and returns its answer; interrupting the parent within that time cancels the child. A child still running after 2 s detaches and runs as a background task: the call returns at once, the parent is notified when it finishes, and an interrupt no longer cancels it (stop it with `x` in the agents panel or by deleting the parent). A workflow's `agent()` call never detaches: it waits for its child, and stopping the run cancels it.
- **Background.** `run_in_background: true` returns at once; when the task finishes, the parent session is notified as for any background task (see Task notifications in `architecture.md`); a workflow run notifies when it completes, fails or is cancelled.
- **Background shells.** A `shell` call that outlives the 30 s foreground grace, or sets `run_in_background`, runs as a task of kind `shell` and answers `Running in the background as task <id>. You will be notified when it finishes; do not poll with sleep. To wait now, call shell with wait: <seconds>.` The note reaches the model at the next step boundary of the turn that started it, or starts a turn when the session is idle. `shell` with `wait: <seconds>` blocks until a background task ends or the time is up, returning the finished note or the current log tail. A `sleep` chained with reading a task log is refused with a pointer to `wait`.
- **Agent types.** The built-in `harness-optimizer`, plus markdown definitions in `agents/` of every `.plasma` layer. A definition's `tools` limits what the child may call. Without `subagent_type` an `agent()` call runs a plain subagent; the model's `agent` tool always does.
- **Permissions.** A child's permission request opens in the child session; its task shows `waiting` until you answer there.
- **Restart.** Subagents running when the server stopped carry on after it starts again. Shell tasks are marked cancelled, and a workflow run's calls run again when the run resumes; restart a cancelled task from the task list.
