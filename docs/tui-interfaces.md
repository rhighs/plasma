# The terminal interface

The TUI is the Rust client in three crates. `crates/plasma-tui` owns rendering, the terminal and the keys. `crates/plasma-tui-core` owns the `AppState` reducer. `crates/plasma-protocol` is the hand-written HTTP and SSE client. This chapter describes the screen contract the client keeps. File references point at the code that enforces each rule.

## The screen contract

The client draws in one of two screens (`terminal.screen`, `--inline` / `--fullscreen`, or `/mode` while running; see [settings](settings.md)).

- **Fullscreen** (the default) owns the alternate screen. The transcript fills the rows above the composer and follows the newest row. `pageup`, `pagedown` and the mouse wheel scroll it; while it is scrolled up, the composer's top border reads `↓ N more · end jumps to latest`, and new output does not move the rows in view. Every item's wrapped rows are cached per width and message revision, so a frame only wraps what changed. A click on a tool call, on the `+N more` row of a long run, on a finished subagent or on an injection strip (`→ aclp(<name>) ...`, `→ plasma injected: ...`) expands that one item in place, and a second click collapses it; the clicked row stays under the pointer. With `tool calls` set to `compact` in `/settings` (the default, fullscreen only), the tool calls of one stretch of an answer, across its steps, fold to one row that says what they did, `✓ ran 2 commands, read 3 files, called endurance 4 times · 4.1s`, with failures counted; a click lists every call under that row, and a click on the row folds it again; a call still running shows under the row. `full` lists each call. A command's output hangs under its row after `⎿` (`\` in the ASCII tier), three lines and then `… N more lines`; the shell's `Exit code: 0` line is hidden, and a nonzero exit marks the row failed with `exit N`. On quit the client leaves the alternate screen, so the shell shows exactly what it showed before.
- **Inline** never enters the alternate screen and never enables mouse reporting. Committed history goes to the terminal's native scrollback, so scrolling, search and copy are the terminal's own (a terminal selects raw cells, so a copy there includes borders and marks; fullscreen selects content only). Mouse reporting would capture the wheel and drag for the whole terminal, not only the viewport, so inline has no click-to-expand: tool calls stay collapsed, and `/fullscreen` shows them expanded. The client owns only an inline viewport at the bottom of the screen. It takes a third of the terminal height, between 6 and 22 rows (`layout::inline_height`). On quit the viewport and the committed rows still on screen are erased and the shell prompt continues where plasma started; rows that already scrolled into the terminal's scrollback stay there, because a terminal cannot erase scrollback selectively.

Every frame is wrapped in a synchronized update, and stream events only mark the screen dirty: the next input or 33 ms tick draws, so a burst of deltas costs one frame. Every exit path, including `SIGTERM`, `SIGINT` and `SIGHUP`, quits through the runtime loop, erases the inline viewport and leaves the cursor on its top row, so the next writer never lands on a stale prompt.

Both screens use the same fixed stack, top to bottom (`layout::viewport_layout`):

| Region | Contents | Size |
|---|---|---|
| Transcript | Fullscreen: the scrolled transcript. Inline: blocks that are not yet committed (the open turn, the newest tool run, and blocks held behind a pending request). | The rows that remain. |
| Request zone | A pending permission or form, drawn inside the composer box with numbered choices. Permission keys: `1`/`a` allow once, `2`/`s` allow always, `3`/`d` or `esc` reject; form choices take their number, `0` dismisses. | Up to 10 rows, then it scrolls (`↑` `↓` `pgup` `pgdn`). |
| Live line | One workflow line for the active session's run. See [workflows](workflows.md#the-live-line). | 1 row, only while a run is live and the viewport has more than 10 rows. |
| Agents | One row per child of the session that still runs or waits, nested under the agent that spawned it: spinner, agent, description, current activity and elapsed time, and a summary row for those scrolled out of view. A finished agent leaves the panel (its result stays in the transcript). Hidden when none runs. | Up to 6 rows. |
| Composer | A rounded box (`╭─╮ │ ╰─╯`, `+-+ |` in the ASCII tier) around the draft behind a `›` marker (`>` in the ASCII tier). The marker and the draft use the terminal's own foreground, so they read on a light or a dark background. A paste over 800 characters or 10 lines shows as one italic `[Pasted text #1 +42 lines]` placeholder that edits as a unit and sends the full text. | Grows with the draft, but always leaves room for its borders and the status line. |
| Status | The footer: model, `ctx ▰▰▰▱▱▱▱│▱▱ NN.N%/<window>` for the newest step: a 10-cell bar (`#`, `-` and `|` in the ASCII tier) with `│` where the server's compaction buffer starts (warning above 70 %, error above 90 %; `ctx N` when the model's window is unknown), `↑in ↓out` tokens, cost, the session's goal, directory and branch, running agents, waiting requests and notices. | 1 row, always the last. |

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

## Where things live

- **Session switching.** `ctrl+s` opens the sessions overlay. It lists every session with its agent, its running or idle state, its cost and its last activity, newest first. `enter` switches. `ctrl+a` lists the children of the active session: loaded child sessions plus parented workflow tasks. `enter` on an empty draft opens the newest child session, and `esc` returns to the parent, one level for each press. There are no tabs and no sidebar.
- **Running indication.** A running turn shows in the live tail: the running tool line uses the running colour and has an elapsed clock. The status line shows `N agents` while children run and `N waiting` while requests are pending. When the terminal has focus and output arrives, the status line shows `new output`. While a request waits, the terminal title changes to `plasma · input needed`. Set `title = false` under `[tui.terminal]` to stop the title updates.
- **Cost.** Session cost is a status-line segment, for example `$0.42`. The sessions and agents overlays also show the cost of each row. A workflow run's cost is the last segment of its live line and of the progress view header.
- **Context.** When the model's context window is known, the status line shows a 10-cell bar, `N%` and the window. A `│` in the bar marks where the next step compacts: the window less the `[compaction] buffer` the server reports through `config.get`; it is absent until the server reports one.

## Overlays

Overlays are on a stack. Only the top overlay receives keys, and each overlay filters its rows as you type. Each overlay draws four non-list states at one fixed height: loading, error, empty, and no filter match.

| Overlay | Opened by | Rows |
|---|---|---|
| sessions | `ctrl+s` | Sessions with state, agent, cost and age. |
| models | `ctrl+t` | Enabled models as `provider/model`. `enter` switches the active session's model on the server. |
| tasks | `ctrl+a`, `/tasks` | Children of the active session. |
| agents | `/agents` | Primary agents. `enter` switches the session's agent, or the next session's without one. |
| commands | `ctrl+p` | The server's slash commands, then the client's. `enter` puts one in the draft. |
| workflows | `ctrl+w`, `/workflows` | Runs across sessions, then the definitions you can launch. |
| approvals | `a` in the progress view, `/approvals` | Saved `always` workflow approvals for this project. `x` or `d` revokes one. |
| help | `?` on an empty draft, `ctrl+g`, `f1`, `/help` | Every command by group with its live chord, the server's commands, then the fixed keys (`plasma_tui_core::help_rows`). `enter` on a command puts it in the draft. |
| settings | `/settings` | Screen, reasoning, theme and tool calls (`compact` or `full`), each with every value it takes and the current one highlighted, saved to `state.toml`; `←` `→` step through the values, `enter` steps forward. Then what this session runs with: `enter` on model, effort or agent opens its picker, on fast, ultracode or reasoning here toggles it (`←` `→` too), on goal or directory starts `/goal ` or `/cd ` in the composer. The branch, the server's connection and configured model, and the command keys are set elsewhere, show faint, and `enter` says where. The cursor skips section titles. |
| theme | `/theme` | The colour tiers; `enter` stores one. |
| skills | `/skills` | Installed skills. `enter` mentions one as `@name` and attaches it to the next prompt. |
| mcp servers | `/mcp` | Configured MCP servers and their state. `enter` connects or disconnects one. |
| integrations | `/connect`, `/login` | Every provider cell that needs a credential, and `custom`. `enter` starts an OAuth login, or `/login <id> ` in the draft for a key or a custom URL. |
| btw | `/btw <question>` | The side answer from `session.generate`; nothing is added to the session. |

A `/` at the start of the draft opens the slash-command popup. It lists the client's own commands and their aliases, from the manifest in `crates/plasma-tui-core/src/commands.rs`, then the commands the server advertises, ranked by the fuzzy scorer; a name that matches none is marked `unknown command`, and submitting it names the closest command instead of sending anything. `/help` lists every command by group with its chord; see [the cheatsheet](cheatsheet.md#slash-commands). An `@` at the start of a word opens the mention popup, which lists agent types, configured references and the files `fs.find` ranks for the typed text. A prompt that mentions an agent type runs that agent on it instead of the session's model. A picked file is sent with the prompt as a `file://` attachment while its `@path` mention stays in the text. While a popup is open, it receives every key: `tab` accepts and `esc` dismisses. `enter` accepts in the mention popup; in the slash popup it submits the draft as typed, so a full command runs on the first press and only `tab` completes one.

The input order is fixed (`keys::KeyState::dispatch`): a pending chord prefix, then the popup, then a permission or form, then a workflow surface, then an overlay, then the global keys and the draft.

## Reasoning toggle

`ctrl+x t` (keybind id `session.toggle.thinking`) shows or hides reasoning for the active session only. The client keeps the choice per session until the process exits. `thinking` under `[tui.session]` (`show` or `hide`) sets the default the first time a session is shown, unless you already toggled that session.

The toggle changes rendering, not history. Blocks that are already committed keep the form they had when the client wrote them. To apply the toggle to history, press `ctrl+l`. While reasoning is hidden, the status line shows `reasoning off`. Reasoning text is dim italic and has no glyph.

## Narrow widths

The layout has one breakpoint, `NARROW_WIDTH = 60`, and a fixed drop order for the status line (`layout::fitted_segments`):

1. Below 60 columns, only the primary segments stay: the model, the context percentage, `N waiting`, and the connection state or `new output`. At exactly 60 columns, all segments stay.
2. At any width, if the line does not fit, secondary segments drop in this order: token usage (`↑in ↓out`), cost, directory and branch, agents, the context bar, then the `reasoning off` keyword.
3. The goal segment is primary. It shows only while the session has a goal: `goal` with `n` once a continuation has run (running colour), `goal paused (reason)` (waiting colour) or `goal done` (done colour), then the goal text dimmed. Directory and branch drop before it, then the text shortens with an overflow marker, then the pause reason goes, and only then does the segment drop. The model and context always stay. A child session shows no goal.
4. If the primary segments alone do not fit, the line is clipped with an overflow marker (`→`, or `>` in the ASCII tier).

The workflow tables follow the same rule (`workflow/progress.rs`). A phase row drops its time, then its state, then its agent count before its title clips. An agent row drops elapsed time, then tokens, then the attempt, then the state, then the waiting time. The status line and the workflow tables never wrap. Code lines never wrap either; they clip with the overflow marker. Prose wraps at grapheme boundaries, so a CJK character or an emoji cluster never splits.

![The client at 60 columns](screenshots/narrow-60.png)
