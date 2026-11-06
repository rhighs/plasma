# Features

## Concepts

| Term | Meaning |
|---|---|
| **Session** | One conversation with the agent, stored in SQLite. New IDs start with `pl_`. See [Sessions](#sessions). |
| **Location** | A project directory. Per-location services (tools, permissions, MCP, providers) are created once per directory. |
| **Service** | The background server that a channel's clients share. See [The background service](../README.md#how-it-works). |
| **Channel** | `stable` for the installed binary, `local` for source runs. Each has its own database, server, port and log. |
| **Agent** | A system prompt, a model and permission rules. `build` (shown as "Plasma") is the only built-in agent; subagents are the ones you define. |
| **Step** | One model call and the tool calls it makes. |
| **Tool** | Something the agent can do: `read`, `edit`, `shell`, `subagent`, `workflow`, … See [Agents and tools](#agents-and-tools). |
| **Permission rule** | `{action, resource, effect}`. `deny` blocks; `allow` and `ask` both run. |
| **Task** | A child session with a status: a subagent, a workflow task or a teammate. |
| **Workflow** | A TypeScript script the server runs step by step, journaling each step so it can resume. |
| **Run** | One execution of a workflow. One active or paused run per session. |
| **Ultra** | The built-in workflow: plan, explore, implement, verify, repair, review, acceptance. |
| **Goal** | A standing objective for a session, with acceptance criteria. The agent sets and completes it with its `goal` tool once every criterion has met evidence. |
| **Criterion** | One acceptance condition of a goal, with recorded evidence (`met` or `unmet`). |
| **Mailbox** | Durable messages between sessions. A message to an idle session arrives as a prompt. |
| **Team** | Named background teammates started with `team_spawn`, sharing a task list. |
| **Model tier** | `fast`, `standard` or `strong`: names that workflows and subagents use instead of a model ID. |
| **Variant** | A model's effort or thinking setting, written `provider/model#variant`. |
| **Compaction** | Summarizing older history into a checkpoint when the context fills up. |
| **Skill** | A `SKILL.md` folder of instructions the agent can load on demand. |
| **Command** | A Markdown prompt template that the server lists; it shows up in the `/` popup. |
| **Hook** | A shell command run on a lifecycle event (before a tool, after a task, …). |
| **Leader key** | `ctrl+x`. A binding shown as `ctrl+x t` means press `ctrl+x`, release, then `t`. In the Rust TUI only the reasoning toggle uses it. |

## Autonomy and permissions

The agent never waits for you. There is no approval mode, no plan mode and no build/plan toggle. When a tool call is checked:

1. The agent's rules are gathered in order: its built-in rules, then the global `permissions` from every config file, then the agent's own `permissions`.
2. The **last** matching rule wins. With no match the result is `ask`.
3. If the result is `deny`, the call fails and the model is told why. Anything else, `allow` or `ask`, runs.

So `deny` is the only effect that changes behaviour. That is also how a read-only agent you define stays read-only: deny everything, then allow a short list of reading tools.

```jsonc
{
  "permissions": [
    { "action": "shell", "resource": "git push*", "effect": "deny" },
    { "action": "edit",  "resource": "migrations/*", "effect": "deny" },
    { "action": "external_directory", "resource": "*", "effect": "deny" }
  ]
}
```

Actions include `read`, `edit`, `shell`, `grep`, `glob`, `webfetch`, `websearch`, `subagent`, `question`, `team`, `workflow` and `external_directory`. `resource` is a wildcard pattern: a path for file tools, the command line for `shell`.

The OpenCode shape still works and is converted: `"permission": {"shell": {"rm -rf*": "deny"}}`.

**Considerations**
- Global rules come after an agent's built-in rules. A global `allow` on `edit` would therefore undo the read-only agents' deny. Write global rules as denies.
- `plasma run` rejects a permission request that still resolves to ask (only a plugin's `permission.evaluate` hook can produce one) unless you pass `--auto`.
- An old `permission_mode` config key or `session.permissions` in `cli.json` is ignored.

## Sessions

A session is a conversation stored in the database. New session IDs start with `pl_`; older `ses_` IDs still load.

| Action | How |
|---|---|
| Open on start | `plasma` opens the newest top-level session; `plasma -s <id>` opens that one |
| New session | Submitting a prompt with no session open creates one. The Rust TUI v1 has no new-session key; `plasma run` starts a headless one |
| Switch sessions | `ctrl+s` opens the sessions overlay; type to filter, `enter` switches |
| Rename, delete | `plasma session rename <id> <title>`, `plasma session delete <id>` |
| Export, import | `plasma session export [id]`, `plasma session import <file>` |

Fork, compact, undo, the context breakdown and transcript search are server operations (`plasma api session.fork`, `session.compact`, `session.revert.*`). The Rust TUI v1 has no commands for them; your terminal's own scrollback search covers the transcript.

**Interrupting.** `ctrl+c` stops whatever is running: generation, a tool, a foreground subagent, a retry wait. One press is enough. The session is left idle and ready. With nothing running, `ctrl+c` clears the draft, and on an empty draft it quits. `esc` never interrupts: it closes popups and overlays and returns from a child session. A running workflow pauses with `p` in its progress view, or when one of its task sessions is interrupted.

**Steering.** `enter` while the agent works steers it: the prompt is delivered at the next safe step boundary.

**Compaction.** When the context nears the model's window (leaving `compaction.buffer` free, 10% by default), plasma writes a checkpoint: older history becomes a summary, or a provider-native compaction where the model supports one, and the last `compaction.keep.tokens` (15000) stay verbatim. Older rows stay in the database. A checkpoint that can't fit the window is refused rather than written.

**Retry.** `ctrl+r` submits the newest rejected prompt again.

**Long sessions.** A session switch writes the recent page (the last 50 messages plus the last turn) to the terminal, with one line that says older history exists. `ctrl+l` writes the retained history again at the current width.

## Goals

A goal is a standing objective that stays in the agent's instructions until it is completed, paused or cleared.

Ask the agent to set, pause or clear a goal; it uses its `goal` tool. The Rust TUI v1 has no goal command or goal indicator.

- Acceptance criteria and completion belong to the agent's `goal` tool.
- Workflows record evidence against each criterion (`met` or `unmet`). Ultra's last phase is an acceptance check.
- The agent records met evidence for every criterion, then ends its completion reply with a line containing only `GOAL COMPLETE`; the harness completes the goal. The agent can also call `goal` with `complete` once every criterion is met. Goals without criteria cannot complete through either agent path. Set a new goal to reopen a completed one, or delete it.
- `goal.auto_continue` sends up to 20 "continue" prompts while the goal is active (on by default; set it to `false` to hand pacing back to you). A completion claim stops continuation even if evidence is missing, but only closes the goal when all criteria are met. Interruption, failure or exhausting the allowance pauses the goal.
- `goal.auto_complete: true` completes the goal as soon as every criterion is met, even without a completion claim.
- Goals belong to the top-level session, not to a subagent's session.

## Workflows

A workflow is a TypeScript script the server runs step by step. Every step is journaled with a fingerprint of its input, so a run survives interrupts, restarts and failures.

Ask the agent to run a workflow and it starts one with its `workflow` tool, with your task as input. Or press `ctrl+w` (or `/workflows`), pick a definition and press `enter`; the TUI asks for launch consent and starts the run without task text, so it works from the session goal. While a run exists, the workflow line above the prompt shows it, and `enter` on the run in `ctrl+w` opens its progress view to pause, resume, stop, restart an agent or save the script.

**Ultra.** The built-in workflow, "Plan, explore, implement, verify, review and fix a coding task, sized to the task":

Every phase runs on the main agent; the plan, explore, review and acceptance prompts ask it not to change files.

| Phase | Tier | What happens |
|---|---|---|
| Plan | strong | Plan: size, steps, what to explore, verify commands, criteria. |
| Explore | fast | Up to 4 parallel explorations. Skipped for small tasks. |
| Implement | strong | Makes the change. |
| Verify | shell | Runs `workflow.verify`. On failure, up to 3 repair tasks (`Repair 1/3` …); still failing fails the run. |
| Review | strong | Reviews the change. Skipped for small tasks. |
| Fix | — | Runs only when the review has blocking findings. |
| Acceptance | standard | Checks each goal criterion and records evidence. Runs when the goal has criteria. |

Without `workflow.verify`, Ultra uses the planner's proposed commands, run through your shell permission rules.

**Controls.** All keys are in the progress view; see [`docs/workflows.md`](workflows.md#using-workflows-in-the-tui).
- `p` pauses a run, and resumes a paused or waiting one: finished steps replay from the journal and the interrupted one runs again. After a server restart, running runs are marked paused; `p` continues them.
- `s` stops the run, `r` restarts the selected agent as a new attempt, `w` saves the script, `f` filters agents by state.
- `enter` drills from phases to agents to one agent's detail; `esc` goes back.
- A launch from the TUI asks once, always or deny. An `always` answer is remembered per project and script digest in `state.json`; `/approvals` lists and revokes them.
- One active or paused run per session.

**Writing a workflow.** Put a file in `.plasma/workflows/<name>.ts` (project) or `~/.config/plasma/workflows/<name>.ts` (global). Project files override global ones, which override built-ins, by name. Three forms are accepted:

```ts
// 1. workflow(name, fn): a global the loader provides; no import or export needed
workflow("fix-and-review", async (ctx) => {
  ctx.phase("Fix")
  const fix = await ctx.task({ title: "Fix tests", prompt: `Make the tests pass. ${ctx.input}` })
  const check = await ctx.verify({ commands: ctx.verifyCommands })
  if (!check.ok) return ctx.fail(check.checks.find((c) => !c.ok)?.output ?? "verification failed")
  const [review, docs] = await ctx.parallel([
    () => ctx.task({ title: "Review diff", prompt: "Review the change.", agent: "review", model: "strong" }),
    () => ctx.task({ title: "Check docs", prompt: "Do docs need updating?", agent: "planner", model: "fast" }),
  ])
  if (!(await ctx.approve({ title: "Ship it?", message: review.text }))) return ctx.fail("not approved")
  await ctx.message("owner", `Done: ${fix.text}`)
  return { review: review.text, docs: docs.text }
}, { description: "Fix failing tests, then review" })

// 2. export default async (ctx) => { … }        (optional: export const description = "…")
// 3. export default { description, inputRequired?, async run(ctx) { … } }
```

| `ctx` member | What it does |
|---|---|
| `input`, `goal`, `verifyCommands`, `run` | The task text, the session goal and criteria, `workflow.verify`, and the run's IDs. |
| `task({title, prompt, agent?, model?, json?, continue?, isolation?, timeout?, optional?, id?})` | Runs a child session as a task and returns `{status, text, data?, sessionID}`. `agent` defaults to `general`. `model` is a tier or `provider/model[#variant]`. `optional` returns failures instead of failing the run. `isolation: "worktree"` runs it in its own git worktree. |
| `parallel([...fns])` | Runs branches concurrently, at most `workflow.max_parallel` at a time. |
| `shell(cmd, opts?)` | Runs a command in the project and returns `{ok, code, output}`. Never throws. |
| `verify({commands, proposed?})` | Runs gate commands. `proposed: true` routes model-suggested commands through shell permissions. |
| `approve({title, message})` | Asks you; the run waits with status `waiting`. |
| `criterion({text, status, evidence})` | Records evidence against a goal criterion. |
| `message(to, text)` | Durable message to `"owner"` or a session ID. |
| `step(id, fn)` | Runs code once and replays its JSON result on resume. |
| `phase(title)`, `log(text)`, `fail(reason)` | Progress, logging, failing the run. |

Steps are keyed by `id`, or by position within their scope. A step whose input changed re-runs; a completed step with the same input replays. A run may start at most `workflow.max_tasks` tasks, retries included. [`docs/workflows.md`](workflows.md) has the full guide.

## Subagents, tasks, teams and mailbox

Everything the agent starts is a **task**: a child session with a status (`pending`, `blocked`, `ready`, `running`, `waiting`, `completed`, `failed`, `cancelled`, `timed_out`).

- **Subagents.** The `subagent` tool runs a child session with another agent. With `background: true` it returns immediately and the parent hears back through the mailbox. `subagent_cancel` stops one. A parent interrupt cascades to foreground children. Subagents nest `experimental.subagent_depth` deep (default 3) and time out after `experimental.subagent_timeout` (default 1 hour).
- **Worktree isolation.** `isolation: "worktree"` (and, automatically, concurrent writing tasks in a workflow) runs a task in its own git worktree. A worktree with no changes is removed when the task ends; one with commits is kept on a `plasma/<task>` branch, and its path is reported. plasma never deletes a worktree that has changes.
- **Teams.** A team exists only when the agent creates one: `team_spawn` adds a named background teammate. Teammates share the `tasklist` tool and reach each other by name with `message`.
- **Mailbox.** Messages (`message`, `request`, `result`, `event`) are durable rows with a read time. A message to an idle session is delivered as a synthetic prompt.

**Seeing them.** `ctrl+a` lists the children of the active session (child sessions and parented workflow tasks) with state, agent, cost and age; `enter` opens one. `enter` on an empty draft opens the newest child, and `esc` returns to the parent. The status line shows `N agents` while children run. Workflow tasks also appear in the run's progress view.

## Agents and tools

| Agent | Mode | What it does |
|---|---|---|
| `build` ("Plasma") | primary | Runs tools autonomously; your deny rules still apply. |
| `general` | subagent | General work. Cannot ask questions, start subagents, teams or workflows. |
| `explore` | subagent | Read-only: `grep`, `glob`, `read`, `webfetch`, `websearch`. |
| `planner` | subagent | Read-only planning: `grep`, `glob`, `read`, and `git status/diff/log/show/ls-files/grep`. |
| `review` | subagent | Read-only review, same tools as `planner`. |
| `compaction`, `title`, `summary` | hidden | Internal: summaries and titles. |

Add or override agents under `agents` in config, or as Markdown files in `agent(s)/`. `@<agent>` in the prompt hands a prompt to a subagent. `plasma debug agents` lists what loaded.

| Tool | What it does |
|---|---|
| `read`, `write`, `edit`, `patch`, `glob`, `grep` | Files and search. |
| `shell` | Runs a command; can run it in the background. |
| `shell_job` | `list`, `status` or `kill` background shell jobs. |
| `webfetch`, `websearch` | Fetch a URL, search the web. |
| `question` | Ask you something (primary agent only). |
| `skill` | Load a skill's instructions. |
| `subagent`, `subagent_cancel` | Start or cancel a child session. |
| `workflow` | `list`, `start`, `status` or `cancel` workflows. |
| `goal` | `get`, `set`, `accept`, `pause`, `resume`, `clear`, record `evidence`, or `complete` when every criterion is met. |
| `tasklist` | Shared team task list: `list`, `create`, `claim`, `assign`, `complete`, `fail`, `cancel`, `wait`, `resume`. |
| `team_spawn` | Start a named background teammate. |
| `message` | `send` or `read` mailbox messages; `to` is a session ID, a teammate name, `lead` or `parent`. |
| `session_list`, `session_read` | List sessions, read a capped transcript of one in your own tree. |
| `session_rename`, `session_move` | Rename the session, move it to another worktree. |
| `models` | Search the model catalog. |
| `list_mcp_resources`, `read_mcp_resource` | MCP resources. MCP tools appear alongside these. |

## Providers and models

- **Catalog.** Providers and models come from a bundled models.dev snapshot. Nothing is fetched unless you set `PLASMA_MODELS_FETCH=1`.
- **Connect.** `plasma auth login` connects a provider or integration. `plasma auth list`, `auth switch` and `auth logout` manage saved accounts.
- **Custom providers.** Add them under `providers` in `plasma.json`. The schemas are **OpenAI Chat Completions** (vLLM, llama.cpp, LM Studio, Ollama, LiteLLM), **OpenAI Responses** and **Anthropic Messages**.
- **Credential store.** API keys entered through `plasma auth login` are stored in the `credential` table of the local database, never in a config file. `{env:…}` and `{file:…}` references stay in the file.
- **Local models.** LM Studio, Ollama and vLLM are probed only when config names them (`"providers": {"ollama": {}}`). Any other OpenAI-compatible provider on localhost lists its models automatically.
- **Picking a model.** `ctrl+m` opens the models overlay; type to filter, `enter` switches the session's model. `plasma models` lists them from the shell. Set a default with `model` in `plasma.json`.
- **Model tiers.** `model_tiers.fast`, `.standard` and `.strong` name models for workflows and subagents. Ultra explores on `fast` and plans, implements and reviews on `strong`. Unset tiers use the session model.

## Skills and commands

plasma reads [Agent Skills](https://agentskills.io) (`SKILL.md` with `name` and `description` frontmatter) from its own directories and from where other agents and [`npx skills`](https://github.com/vercel-labs/skills) install them.

| Scope | Locations, lowest to highest precedence | Default |
|---|---|---|
| global | Claude Code plugins and `~/.claude/skills` | off |
| global | `~/.config/opencode/skill(s)` | on |
| global | `~/.config/agents/skills`, `~/.agents/skills` | on |
| global | `~/.config/plasma/skill(s)`, `skills` paths in the global config | on |
| project | `<dir>/.claude/skills` | off |
| project | `<dir>/.opencode/skill(s)` | on |
| project | `<dir>/.agents/skills` | on |
| project | `<dir>/.plasma/skill(s)`, `skills` paths in project config | on |

A later skill with the same name replaces an earlier one, so project beats global and plasma's own directories beat other agents'. New skills are picked up without a restart. `metadata.plasma/autoinvoke: false` hides a skill from automatic use; ask the agent to load it by name.

Commands (`command(s)/*.md` prompt templates) follow the same scope order, including OpenCode's `command(s)` directories.

```sh
plasma skills install vercel-labs/agent-skills --skill frontend-design   # into ./.agents/skills
plasma skills install owner/repo#v1 -g                                    # into ~/.agents/skills
plasma skills install ./my-skills -y                                      # every skill found
plasma skills list
plasma skills remove frontend-design [-g]
```

`install` (alias `add`) finds skills the way `npx skills add` does, never runs code from the source, and writes the same `skills-lock.json` / `~/.agents/.skill-lock.json` entries, so `npx skills list` and `update` keep working.

**Claude Code.** Claude Code skills, commands, enabled plugins and MCP servers load only when you turn them on with `"compat": {"claude": {"skills": true, "mcp": true}}` in `plasma.json`. plasma never writes Claude Code's files. See [`docs/skills.md`](skills.md).

## MCP servers

Add servers under `mcp.servers` (see the [reference](configuration.md#mcp-server-entries)), or from the shell:

```sh
plasma mcp add github -- github-mcp-server stdio           # local, into the project config
plasma mcp add docs --url https://mcp.example.com/mcp --global   # remote, into the global config
plasma mcp auth docs                                        # OAuth login for a remote server
plasma mcp list
```

- Servers from the global config run once per server process and are shared by every project; project servers run per project.
- stdio servers run in their own process group and retry a timed-out cold start.
- `plasma mcp list` shows each server's status. The Rust TUI v1 has no MCP view.
- With `compat.claude.mcp`, servers from `~/.claude.json` and approved `.mcp.json` entries load too, read-only, marked `from Claude`.

## Lifecycle hooks

Hooks run a shell command on a lifecycle event:

```jsonc
{
  "hooks": {
    "BeforeTool":    [{ "matcher": "shell", "command": "./scripts/guard.sh" }],
    "TaskCompleted": [{ "command": "notify-send 'task done'" }]
  }
}
```

| Events | |
|---|---|
| Workflows | `WorkflowStart`, `WorkflowStop` |
| Tasks | `TaskCreated`, `TaskStarted`, `TaskCompleted`, `TaskFailed` |
| Tools | `BeforeTool`, `AfterTool`, `ToolFailed` |
| Model | `BeforeModel`, `AfterModel` |
| Compaction | `BeforeCompact`, `AfterCompact` |
| Idle | `AgentIdle` |

- The command gets the event as JSON on stdin, plus `PLASMA_HOOK_EVENT`, `PLASMA_PROJECT_DIR` and `PLASMA_SESSION_ID`.
- `matcher` is an exact name, names joined with `|`, or a regular expression.
- Exit 0 continues; stdout may be `{"decision": "block", "reason": "…"}` or add `context`. Exit 2 blocks, with stderr as the reason. Other exit codes are reported and ignored.
- `timeout` defaults to 30000 ms. A command that starts with `plasma ` runs this same binary.

## Theme and terminal tiers

The Rust TUI v1 has one palette, Console. Colour only carries state: running (amber), waiting (blue), done (green), failed (red), queued (grey). Agent roles get an emoji mark (🧭 planner, 🔎 explore, 🛠️ build, 🔍 review, 🧪 verify), never a colour. There is no theme picker, no light palette and no custom theme file in v1; `theme.name` in `cli.json` is accepted and maps to Console.

Two tiers adapt the palette to your terminal without moving any column:

- **Colour:** `truecolor`, `256`, `16` or `mono`. `PLASMA_COLOR` wins, then `NO_COLOR` (mono, bold kept), then `COLORTERM` and `TERM`. Anything unrecognised gets 16 colours. `TERM=dumb` is refused with a message.
- **Glyphs:** `blocks` or `ascii`. `PLASMA_GLYPHS` wins; `LC_ALL=C` or `LC_CTYPE=C` gives ASCII. `PLASMA_EMOJI=off` replaces role emoji with two-letter marks.

[`docs/themes.md`](themes.md) has the role table and the detection rules.

## The interface

The TUI never switches to the alternate screen. Finished output is written once into your terminal's scrollback, so you scroll, search and copy with the terminal. Only a small viewport at the bottom is live (a third of the height, 6 to 22 rows), stacked top to bottom:

| Region | What it holds |
|---|---|
| Live tail | The open turn, the newest tool run, and anything held behind a pending request. |
| Request zone | A pending permission (`a` allow once, `s` allow always, `d` reject) or a form. |
| Workflow line | The active session's run: name, phase, agents, bar, percentage, elapsed or `resumes in`, cost. |
| Prompt | The draft behind `›`. `!` on an empty draft switches to shell mode; `esc` leaves it. |
| Status line | Model, `ctx N%` with a bar, `↑in ↓out`, cost, directory and branch, `N agents`, `N waiting`, `reasoning off`, connection state or `new output`. |

A finished block is committed to scrollback only when it is complete, is not the newest tool run, and no request is pending. `ctrl+o` expands the newest tool run. A session switch clears the screen's scrollback and writes the recent page of the new session; `ctrl+l` writes history again at the current width.

Overlays (`ctrl+s` sessions, `ctrl+m` models, `ctrl+a` tasks, `ctrl+p` commands, `ctrl+w` workflows, `ctrl+g`, `f1` or `?` help) open above the prompt and filter as you type; `enter` selects, `esc` closes. `/` opens the slash-command popup with the client's commands (`/help`, `/new`, `/goal`, `/models`, `/settings`, …) and the ones the server lists, and `@` the mention popup for agents and files.

Below 60 columns the status line keeps only the model, the context percentage, `N waiting` and the connection state. [`docs/tui-interfaces.md`](tui-interfaces.md) has the full screen contract.

**Exit.** `ctrl+c` on an empty, idle prompt quits. The terminal is restored on quit, on a panic and on SIGTERM, SIGINT or SIGHUP.

## Terminal notes

- **No mouse capture.** The TUI never turns on mouse reporting, so selection and copy are always the terminal's.
- **Newlines.** `enter` submits. `ctrl+j` and `alt+enter` always insert a newline; `shift+enter` does where the terminal reports it (the Kitty keyboard protocol). Terminals that send a bare Enter for Shift+Enter submit instead; in tmux 3.2+ run `set -s extended-keys on`.
- **Kitty keyboard protocol.** Requested only when a startup probe says the terminal supports it. If a terminal accepts it but misreports keys, set `"terminal": {"kitty_keyboard": false}` in `cli.json`. Without it, `ctrl+m` arrives as `enter`; rebind `model.list` if you need the models overlay on such a terminal.
- **Clipboard.** Copies are sent with OSC 52, which terminals never acknowledge, so the TUI says the copy is unconfirmed. In tmux, forward OSC 52 with `set -g set-clipboard on`.
- **Scrollback clearing.** A session switch sends `CSI 3 J` to drop the old session's scrollback. Terminals and multiplexers that ignore it keep the old rows above the new page.
- **Logs.** The TUI logs to `~/.local/share/plasma/log/tui.log` (mode 0600, redacted, rotated at 2 MiB). After a crash it restores the terminal and prints that path.
- **Windows.** Use Windows Terminal or another console with VT support. Logs and state go under `%USERPROFILE%\.local`, which has no mode bits; the profile directory's ACL protects them.
