---
name: cascade
description: Authoring reference for workflow scripts run with the workflow tool
disable-model-invocation: true
user-invocable: false
---
Reference for writing a script for the `workflow` tool. The user opted in with the word "cascade" for this turn. Say the expected size (agents, rough time) in one line before you launch.

A script starts with `export const meta = { name, description, phases: [{ title, detail? }] }`, a pure literal (no variables, calls or spreads). Plain JavaScript follows; it may `await` and `return`. The return value is delivered to you when the run ends, so return a small summary, not raw agent output.

## Globals

| Call | What it does |
|---|---|
| `agent(prompt, opts?)` | Runs one subagent and returns its final text, or parsed JSON when `opts.schema` is set. Options: `label`, `phase`, `model` (`<cell>/<model>`, optional `#effort`), `effort`, `subagent_type`, `schema`, `isolation: "worktree"` (runs the agent in its own git worktree so parallel writers do not collide; the result names the worktree path and branch when changes are kept). |
| `parallel([() => agent(...), ...])` | Runs thunks together, at most 4 agents at once, results in order. Pass functions, not promises. A failed thunk gives `null`. |
| `pipeline(items, stage1, stage2, ...)` | Streams each item through the stages with no barrier between stages; a stage gets `(previous, item, index)`, and `null` drops the item. |
| `phase(title)` | Later `agent()` calls belong to that phase. |
| `args` | The `args` the tool was given. |
| `log(text)` | Adds a line to the run's log. |

Use `pipeline` when items are independent and stage two can start for item A while item B is still in stage one. Use `parallel` when the next step needs every result (a barrier), such as a verify pass over all findings.

## Rules

- Deterministic: `Math.random()` and `Date.now()` throw. Resume replays finished `agent()` calls from the journal by a hash of the prompt and options plus the occurrence number, so build prompts only from `args`, constants and earlier results. Change a prompt and that call runs again, and so does anything after it that depends on it.
- Children have no parent context. Every prompt names the files, the goal, the output format and what not to touch, and includes the data it needs.
- Give a read-only job to a reader and say so in the prompt. Tell writers which files they own, so parallel writers never edit the same file.
- Use `schema` (`{type: "object", required: [...], properties: {...}}`) for anything you will branch on or count. The reply is validated, with two correction retries.
- Verify adversarially: a second agent, with fresh context, tries to refute each finding or fix and cites file:line. Keep only what survives.
- Size it: agents cost tokens. Use the fewest agents that cover independent work; do small steps inline in the script.
- The run is in the background. After launching, tell the user it started and end your turn; the result arrives as a notification. The turn that notification starts keeps the opt-in, so you can relaunch or `resume_from` without the user typing the word again. A run a server restart paused is announced the same way, with its id.

## Launching

`workflow({script})` saves your script under the session's data dir and returns its path and the run id. `script_path` must be under the project directory or that save directory. To change it, edit that file and call `workflow({script_path, resume_from: <run id>})`: finished `agent()` calls whose prompts did not change replay without running. `workflow({name, args})` runs a saved or built-in definition.

## Example

```js
export const meta = {
  name: "audit-auth",
  description: "Audit routes for missing authentication and verify each finding",
  phases: [{ title: "Map", detail: "one agent per route" }, { title: "Verify", detail: "try to refute every finding" }],
}

const found_schema = {
  type: "object",
  required: ["findings"],
  properties: { findings: { type: "array", items: { type: "string" } } },
}

phase("Map")
const found = await pipeline(args.routes, (route) =>
  agent(
    `Read-only. In the repository at the current directory, audit the "${route}" route handler for missing authentication. ` +
      `Return findings as file:line plus one sentence each. Return an empty list when there are none.`,
    { label: `audit ${route}`, schema: found_schema },
  ),
)

phase("Verify")
const checked = await parallel(
  found.filter((f) => f && f.findings.length).map((f, i) => () =>
    agent(
      `Read-only. Try to refute each of these authentication findings by reading the cited code. ` +
        `Reply with the findings that still hold, with file:line:\n${f.findings.join("\n")}`,
      { label: `refute ${i}` },
    ),
  ),
)
return checked.filter((c) => c)
```
