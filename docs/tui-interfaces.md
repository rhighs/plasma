# The terminal interface

The TUI is the Rust client in three crates. `crates/plasma-tui` owns rendering, the terminal and the keys. `crates/plasma-tui-core` owns the `AppState` reducer. `crates/plasma-protocol` is the hand-written HTTP and SSE client. This chapter describes the screen contract the client keeps. File references point at the code that enforces each rule.

## The screen contract

The client draws in one of two screens (`terminal.screen`, `--inline` / `--fullscreen`, or `/mode [inline|fullscreen]` while running; see [settings](settings.md)).

- **Fullscreen** (the default) owns the alternate screen.
  - Scrolling: The transcript fills the rows above the composer and follows the newest row. `pageup`, `pagedown` and the mouse wheel scroll it; while it is scrolled up, the composer's top border reads `↓ N more · end jumps to latest`, and new output does not move the rows in view. Every item's wrapped rows are cached per width and message revision, so a frame only wraps what changed.
  - Expanding: A click on a tool call, on the `+N more` row of a long run, on a finished subagent or on an injection strip (`→ aclp(<name>) ...`, `→ plasma injected: ...`) expands that one item in place, and a second click collapses it; the clicked row stays under the pointer.
  - Tool calls: With `tool calls` set to `compact` in `/settings` (the default, fullscreen only), the tool calls of one stretch of an answer, across its steps, fold to one row that says what they did, `✓ ran 2 commands, read 3 files, called endurance 4 times · 4.1s`, with failures counted; a click lists every call under that row, and a click on the row folds it again; a call still running shows under the row. `full` lists each call.
  - Output: A command's output hangs under its row after `⎿` (`\` in the ASCII tier), three lines and then `… N more lines`; the shell's `Exit code: 0` line is hidden, and a nonzero exit marks the row failed with `exit N`. The row also says what the tool reported about the result, in words so no colour tier is needed: `timed out`, `signal N`, `cancelled`, `truncated` (the tool itself cut the output; `… N more lines` is only the display fold), `no matches` (a search that ended without an error and said so), and `started in background` for a shell that only launched a task, whose own completion arrives later as a task note. Only a fact the tool recorded makes a tag; an old event without them keeps the exit code read from its text and claims nothing else, and a result whose text merely says no matches is not tagged. An expanded call ends with `output truncated by the tool (N bytes omitted)` when the tool cut its output, and `exit 0` for a command that succeeded.
  - Copying: `/copy` writes the whole retained transcript as plain text through OSC 52 and the local clipboard command, and says `copied N lines` (`nothing to copy` when empty). `/copy-command` writes the newest shell command to the clipboard as exact text through OSC 52, in either screen: nothing runs, no variable is expanded and the composer mode stays; the status line says `command copy sent`, not `command copied`, unless tmux confirmed it, because a terminal does not confirm an OSC 52 write. There is no click target for it yet.
  - Quit: On quit the client leaves the alternate screen, so the shell shows exactly what it showed before.
- **Inline** never enters the alternate screen and never enables mouse reporting. Committed history goes to the terminal's native scrollback, so scrolling, search and copy are the terminal's own (a terminal selects raw cells, so a copy there includes borders and marks; fullscreen selects content only). Mouse reporting would capture the wheel and drag for the whole terminal, not only the viewport, so inline has no click-to-expand: tool calls stay collapsed, and `/mode fullscreen` shows them expanded. The client owns only an inline viewport at the bottom of the screen. It takes a third of the terminal height, between 6 and 22 rows (`layout::inline_height`). On quit the viewport and the committed rows still on screen are erased and the shell prompt continues where plasma started; rows that already scrolled into the terminal's scrollback stay there, because a terminal cannot erase scrollback selectively.

Every frame is wrapped in a synchronized update, and stream events only mark the screen dirty: one draws at once when the last frame is older than 16 ms, else at the end of that gap, so a burst of deltas costs one frame per 16 ms. Every exit path, including `SIGTERM`, `SIGINT` and `SIGHUP`, quits through the runtime loop, erases the inline viewport and leaves the cursor on its top row, so the next writer never lands on a stale prompt.

Both screens use the same fixed stack, top to bottom (`layout::viewport_layout`):

| Region | Contents | Size |
|---|---|---|
| Agents | The main session and its live agent tree. An arrow marks the session being viewed. A running agent spins here and at its spawning call in the transcript; finished results stay in the transcript, not in the pinned list. Each row shows `in`, the prompt of the agent's newest finished step with its cached part (the context it sent last, not a running sum), and `out`, its output across every step; `-` means the provider reported no usage. Narrow rows hide token counts before elapsed time. Workflow rows show `tok total`, which sums every step. | Up to 10 rows. |
| Transcript | Fullscreen: the scrolled transcript. Inline: blocks that are not yet committed (the open turn, the newest tool run, and blocks held behind a pending request). | The rows that remain. |
| Request zone | A pending permission or form, drawn inside the composer box with numbered choices. Permission keys: `1`/`a` allow once, `2`/`s` allow always, `3`/`d` or `esc` reject; form choices take their number, `0` dismisses. | Up to 10 rows, then it scrolls (`↑` `↓` `pgup` `pgdn`). |
| Live line | One workflow line for the active session's run. See [workflows](workflows.md#the-live-line). | 1 row, only while a run is live and the viewport has more than 10 rows. |
| Composer | A rounded box (`╭─╮ │ ╰─╯`, `+-+ |` in the ASCII tier) around the draft behind a `›` marker (`>` in the ASCII tier). The marker and the draft use the terminal's own foreground, so they read on a light or a dark background. A paste over 800 characters or 10 lines shows as one italic `[pasted text #1 +42 lines]` placeholder that edits as a unit and sends the full text. The right end of the top border shows a provider retry (`retrying in 4s · attempt 2 of 8: reason`) while the step waits; it goes when the step recovers or the turn ends. The right end of the bottom border shows the newest notice, such as `copied`; an informational notice goes after about three seconds and an error stays until the next prompt or command. | Grows with the draft, but always leaves room for its borders and the status line. |
| Status | The footer: model, context usage (`% used/limit`), `↑in ↓out` tokens, cost, the session's goal, directory and branch, running agents and waiting requests. | 1 row, always the last. |

The composer and the status line always exist. When rows are short, the agents panel, the live line and the request zone shrink before the composer does.

## Commit eligibility

`transcript::Renderer::plan` splits every render pass into rows to commit and rows to keep live. A block is committed to scrollback only when all of these conditions are true:

- It is complete. A streaming text block or a running tool run stays live.
- It is not the newest tool run. The newest run stays in the viewport while the turn may add calls to it.
- No earlier block is still live. Order is kept: when one block is held, every later block is held too.
- No permission or form is pending. A request stays next to the conversation it interrupts.

The client writes a committed block once, above the viewport, and never repaints it.

Two operations write history again:

- **Session switch.** The client clears the viewport and sends `CSI 3 J` to clear the terminal's scrollback. Then it writes the recent page of the new session: the last 50 messages plus the last turn, with one omission line when older history exists. A terminal that ignores `CSI 3 J` keeps the old rows above.
- **`ctrl+l` re-emit.** The client writes every retained block again at the current width, with no omission line. Use it after a resize: committed rows keep the width they were written at.

On history refresh, the client matches tool calls by their original call ID.
A response cannot overwrite a terminal result observed after its fetch began
with another terminal result. A completed assistant returned by a fresh read
can replace or omit an older tool call in the retained transcript. This does
not rewrite rows already emitted to inline scrollback.

## Transcript cards

Assistant messages can use a fenced `ui` block with one JSON object per line. Plasma supports two components from the desktop catalog: `key-value` and `table`. Use normal Markdown when it reads better.

````markdown
```ui
{"type":"key-value","title":"Build","items":[{"key":"Checks passed","value":3},{"key":"Ready","value":true}]}
{"type":"table","caption":"Plans","columns":["Plan","Seats"],"rows":[["Free",1],["Team",10]]}
```
````

`title` and `caption` are optional. Values can be strings, numbers, booleans or `null` (empty). Use up to 16 facts or 8 columns and 40 rows per component. Plasma waits for the closing fence, then renders the block using the terminal's theme and width. Tables that don't fit as columns show labeled rows and report how many rows didn't fit the display limit. Unsupported components, invalid JSON and blocks that exceed the display limits stay as source. Cards are read-only; they don't execute actions or change the saved message.

A successful result from the `endurance` MCP server's `ticket_get` tool gets a separate Endurance ticket card once the tool call is visible. It shows the ticket's status, open blocker count and next step when supplied by Endurance. Expand the call in fullscreen to see the tool output, subject to the usual MCP output limit. Other tool results still use the normal output view.

To encourage cards and diagrams, add a note like this to your global `~/.plasma/APPEND.md` (see [settings](settings.md)):

> Use a `ui` card for a short collection of facts (`key-value` with `items: [{key, value}]`) or a comparison (`table` with `columns` and `rows`). Write one complete JSON object per line in the fence. Don't repeat a visible Endurance ticket card or present inferred ticket status as fact. When explaining systems or flows, proactively use a small fenced `mermaid` diagram if it makes relationships, branches, state or handoffs clearer. Prefer `flowchart TD` or `sequenceDiagram`, keep labels short, and state the takeaway in prose so a source-only fallback still makes sense.

## Home

`/home` shows one screen with the state of Plasma in the area above the composer, instead of an empty transcript. `plasma` without `-c` or `-s` does not open it: it starts a new conversation with the plain empty view. `esc` or typing returns to the conversation, `/new` does too, and sending a prompt starts a session and replaces the home with that session's transcript. It is not a modal: the composer stays focused, with the placeholder `start a new session in <dir>`, and overlays open over the same composer box as usual. Rows come from the session list, tasks, workflow runs and stems the client already holds (`plasma_tui_core::home`); drawing is `plasma-tui/src/home.rs`.

- **Header.** `plasma <version>`, the model with its effort, the working directory, then free disk and RAM from the status bar's sampler. A low resource the server reports (`[resources]`) replaces its reading and uses the warning colour. A narrow view drops the directory, then RAM, then disk. The server's uptime is not in the protocol, so it is not shown.
- **Now.** Running sessions with `working`, `needs you` (a request waits in the session or one of its subagents), `retrying` or `waiting` (a provider asked a task to wait) and the time since the run started; running tasks and subagents; live workflow runs with the running phase, `n/m agents`, cost and elapsed time; running stem runs. The title shows the total; each kind keeps its top few rows.
- **Recent.** Sessions that are not running, this directory first, newest first, each with its directory name and age.
- **Stems.** The enabled stem with the earliest next run first, with its last result (`ok`, `failed`, `skipped`, `paused`) and `next in 5m`.
- **Rows.** Every panel has a quiet title, rows as `{name} · {state} · {when}`, and a one-line empty state: `nothing running`, `no sessions yet`, `no stems`. Colour carries the state (`TextRole::Running`, `Waiting`, `Done`, `Failed`, a retry in `FeedbackWarning`); the separator and the pointer follow the glyph tier.
- **Layout.** Two columns from 100 columns (Now on the left, Recent above Stems on the right); below that one stack, Now, Recent, Stems. A short view trims the lowest-priority panel first and ends it with `+N more`; the header and the hint line stay, and the composer never shrinks for the home.
- **Keys.** With an empty draft, `tab`, `shift+tab` and the arrows move a selection over the rows and `enter` opens it through the action that already opens that kind of row: a session opens as from the sessions list, a run opens in the workflows overlay on its progress view, a stem opens the `/stem` list on that stem. `esc` returns to the conversation and any typed character goes to the composer. The single hint line is built with the shared `key_hints`.
- **Data.** Opening the home (for `/home`, and on reconnect while it shows) reads the running sessions, the recent workflow runs and the stems once. After that, events keep them current: no polling is added. Tasks appear from task events, so a subagent that started before the client attached shows once it next changes.

## Where things live

- **Session switching.** `ctrl+s` opens the sessions overlay. It lists every session with its agent, its running or idle state, its cost and its last activity, newest first. `enter` switches. `ctrl+a` lists the children of the active session: loaded child sessions plus parented workflow tasks. `enter` on an empty draft opens the newest child session, and `esc` returns to the parent, one level for each press. There are no tabs and no sidebar.
- **Running indication.** A running turn shows in the live tail: the running tool line uses the running colour and has an elapsed clock. The status line shows `N agents` while children run and `N waiting` while requests are pending. While the view is scrolled away from the newest output, or the terminal is unfocused when output arrives, the status line shows `new output` until you return to the tail with the terminal focused. While a request waits, the terminal title changes to `plasma · input needed`. Set `title = false` under `[tui.terminal]` to stop the title updates.
- **Low resources.** While the server reports low disk space or memory (`[resources]` in [settings](settings.md)), the status line shows `disk low: 3.1 GiB free` or `memory low: 0.8 GiB available` in the warning colour, one entry per low resource. It is a primary segment, so it stays at narrow widths, and it clears when the server reports recovery. It is not part of the transcript: the model's own copy of the warning appears as a `plasma injected` strip.
- **Quiet mode.** `/quiet` (also in the `ctrl+p` palette) hides the transcript notes of background tasks that finished well, and `/quiet off` shows them again; it is not saved between runs. The status line says `quiet (N hidden)` while it is on, in every width and tier. It changes only what the transcript shows: the events, the tasks, search, and every permission, form, failed, timed-out or cancelled task note stay as they were, the bell and title for a pending request still fire, and nothing moves the composer, its draft or the open overlay. `N waiting` counts pending permissions and questions that hold their asker, which block until you answer; `N questions` counts the questions agents posted without waiting (see [question inbox](#question-inbox)); the connection segment (`reconnecting`, `offline`) is separate, so a lost stream is never read as work waiting on you.
- **Cost.** Session cost is a status-line segment, for example `$0.42`. The sessions and agents overlays also show the cost of each row. A workflow run's cost is the last segment of its live line and of the progress view header.
- **Context.** When the model's context window is known, the status line shows a 10-cell bar, `N%` and the window. A `│` in the bar marks where the next step compacts: the window less the `[compaction] buffer` (or `at` percent of it) the server reports through `config.get`; it is absent until the server reports one.

## Overlays

Overlays are on a stack. Only the top overlay receives keys, and each overlay filters its rows as you type. Each overlay draws four non-list states at one fixed height: loading, error, empty, and no filter match.

| Overlay | Opened by | Rows |
|---|---|---|
| sessions | `ctrl+s` | Sessions with state, agent, cost and age. |
| models | `ctrl+t` | Enabled models as `provider/model`. `enter` switches the active session's model on the server. |
| tasks | `ctrl+a`, `/tasks` | Children of the active session. |
| questions | `/questions` | Questions agents asked, from every session. |
| commands | `ctrl+p` | The server's slash commands, then the client's. `enter` puts one in the draft. |
| workflows | `ctrl+w`, `/workflows` | Runs across sessions, then the definitions you can launch. |
| approvals | `a` in the progress view, `/approvals` | Saved `always` workflow approvals for this project. `x` or `d` revokes one. |
| help | `?` on an empty draft, `ctrl+g`, `f1`, `/help` | Every discoverable command by group with its live chord, the server's commands, then the fixed keys (`plasma_tui_core::help_rows`). `enter` on a command puts it in the draft. |
| settings | `/settings` | Screen, reasoning, theme and tool calls (`compact` or `full`), each with every value it takes and the current one highlighted, saved to `state.toml`; `←` `→` step through the values, `enter` steps forward. Then what this session runs with: `enter` on model, effort or agent opens its picker, on fast or reasoning here toggles it (`←` `→` too), on goal or directory starts `/goal ` or `/cd ` in the composer. The branch, the server's connection and configured model, and the command keys are set elsewhere, show faint, and `enter` says where. The cursor skips section titles. |
| theme | The **Theme** row in `/settings` (or typed `/theme`) | The colour tiers; `enter` stores one. |
| skills | `/skills` | Browse the skills you can run (built-in, personal, project and plugin) with their scope, argument hint and description. `enter` starts `/name ` in the draft. A skill with `user-invocable: false` is not listed. Opening it also reloads the slash-command list, so skills added since the client started complete too. |
| mcp servers | `/mcp` | Configured MCP servers and their state. `enter` connects or disconnects one. |
| search | `/search` | A literal, case-insensitive search of the retained history of the active session, including folded tool input and output and excluding hidden reasoning. The query is typed; `up` / `down` step through the hits and wrap (the title shows `n / total` and says `wrapped`), `pgup` / `pgdn` scroll the hit's block, and every hit in it is reversed, the current one also bold and underlined. In fullscreen, `enter` closes the view, opens only the tool run that holds the hit and scrolls the transcript to the top of its block; the place it left goes on a stack of 32, and `/return` scrolls back to it. A place whose block was pruned, or a hit the transcript does not show, is reported in the status line and nothing moves; a session switch clears the stack. Inline has no `enter` jump: committed rows are the terminal's own scrollback, so the view is read-only and `esc` returns to the prompt. The draft, the focus and the scroll position of the transcript stay as they were. |
| inspect | `/inspect` | Four tabs: overview, context, tools, servers. Tabs cycle with `←`/`→` or `tab`/`shift+tab`; `up`/`down` moves the active tab's selection; `r` refreshes; `esc` closes. |
| integrations | `/connect`, `/login` | Every provider cell that needs a credential, and `custom`. `enter` starts an OAuth login, or `/login <id> ` in the draft for a key or a custom URL. |
| btw | `/btw <question>` | The side answer from `session.generate`; nothing is added to the session. |

A `/` at the start of the draft opens the slash-command popup. It lists the client's own commands and their aliases, from the manifest in `crates/plasma-tui-core/src/commands.rs`, then the commands the server advertises, which include every skill, command and plugin name (`/superflow`, `/superflow:brainstorm`, `/brainstorm`) with its argument hint, ranked by the fuzzy scorer; a name that matches none stays plain text and submits as a prompt, including absolute paths. `/help` lists every command by group with its chord; see [the cheatsheet](cheatsheet.md#slash-commands). An `@` at the start of a word opens the mention popup, which lists agent types, configured references and the files `fs.find` ranks for the typed text. A prompt that mentions an agent type runs that agent on it instead of the session's model. A picked file is sent with the prompt as a `file://` attachment while its `@path` mention stays in the text. While a popup is open, it receives every key: `tab` accepts and `esc` dismisses. `enter` accepts in the mention popup; for a leading slash command it completes and runs the highlighted command. `tab` completes without running it.

The input order is fixed (`keys::KeyState::dispatch`): a pending chord prefix, then the popup, then a permission or form, then a workflow surface, then an overlay, then the global keys and the draft.

## Question inbox

A `question` call with `blocking: false` posts the question and lets the agent go on. The question waits in the inbox and never takes the request zone, the keys or the focus: the status line shows `N questions` and nothing else changes. `/questions` lists every open question from every session, oldest first, with the question, the agent and session that asked it, how long ago, and `waits` when its asker holds for the answer or `stale` when its asker has finished. `enter` opens the question in the request zone, over whatever session is active, with its answer kept as you left it; the usual form keys answer it, and `esc` puts it back in the inbox without losing the draft. `d` dismisses the highlighted question. A stale question cannot be answered, only dismissed. The answer goes by the question's id to the session that asked, never to the session on screen; a question answered or dismissed elsewhere, or expired, is refused and the inbox reloads.

## Skill invocations

The transcript keeps the typed `/name args` and shows `Loading skill /name…` right below it. That line updates in place to show that the skill loaded, failed or was canceled. The loaded instructions are collapsed by default.

## Reasoning toggle

`ctrl+x t` (keybind id `session.toggle.thinking`) shows or hides reasoning for the active session only. The client keeps the choice per session until the process exits. `thinking` under `[tui.session]` (`show` or `hide`) sets the default the first time a session is shown, unless you already toggled that session.

The toggle changes rendering, not history. Blocks that are already committed keep the form they had when the client wrote them. To apply the toggle to history, press `ctrl+l`. While reasoning is hidden, the status line shows `reasoning off`. Reasoning text is dim italic and has no glyph.

## Narrow widths

The layout has one breakpoint, `NARROW_WIDTH = 60`, and a fixed drop order for the status line (`layout::fitted_segments`):

1. Below 60 columns, only the primary segments stay: the model, `N waiting`, and the connection state or `new output`. At exactly 60 columns, all segments stay.
2. At any width, if the line does not fit, secondary segments drop in this order: token usage (`↑in ↓out`), cost, directory and branch, agents, then the `reasoning off` keyword.
3. The goal segment is primary. It shows only while the session has a goal: `goal` with `n` once a continuation has run (running colour), `goal paused (reason)` (waiting colour) or `goal done` (done colour), then the goal text dimmed. Directory and branch drop before it, then the text shortens with an overflow marker, then the pause reason goes, and only then does the segment drop. The model always stays. A child session shows no goal.
4. If the primary segments alone do not fit, the line is clipped with an overflow marker (`→`, or `>` in the ASCII tier).

The workflow tables follow the same rule (`workflow/progress.rs`). A phase row drops its time, then its state, then its agent count before its title clips. An agent row drops elapsed time, then tokens, then the attempt, then the state, then the waiting time. The status line and the workflow tables never wrap. Code lines never wrap either; they clip with the overflow marker. Prose wraps at grapheme boundaries, so a CJK character or an emoji cluster never splits.

![The client at 60 columns](screenshots/narrow-60.png)
