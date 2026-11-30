# The terminal interface

`crates/plasma-tui` handles terminal I/O, input dispatch, layout, rendering, and host stats; `crates/plasma-tui-core` runs the pure `AppState` reducer.

## Screen modes

Run in fullscreen or inline mode via `[tui.terminal] screen`, `--fullscreen` / `--inline`, or `/mode [inline|fullscreen]` at runtime (see [settings](settings.md)). Both modes pin an animated plasma orb header at the top of the viewport (scaling down on narrow or short terminals and stepping to static styling under `NO_COLOR`).

Tool output defaults to `compact` in `/settings` across both modes: finished model `shell` and MCP calls render as a single clean header (with failure details when a command fails), while active calls display their live state and elapsed clock. Commands you type yourself in shell mode (`!` and `&`) keep their output preview. Switch to `full` in `/settings` to show previews by default.

- **Fullscreen (default)**: Uses the terminal's alternate screen.
  - **Scrolling**: Transcript fills the area above the composer and follows live output automatically. Scroll with `pageup`, `pagedown`, or the mouse wheel; while scrolled back, the top composer border displays `↓ N more · end jumps to latest` and incoming chunks keep your viewport stable. Wrapped rows cache per width and message revision so frames re-wrap only changed items.
  - **Click to expand**: Click any tool call, a `+N more` group summary, a finished subagent, or a `→ plasma injected` strip to toggle full details in place without shifting the row under your cursor.
  - **Background shell viewer**: Running background shell commands appear in the anchored tasks panel with distinct shell visuals (`▁▃▅▇` activity bar, `$` prefix, and `bg` badge). Click a shell row (or highlight it and press `enter`, or open it from `/tasks`) to enter the live `ShellView` stream viewer: read the full command, watch streaming output from the task log tail (up to 512 KiB), scroll with arrows/page keys/wheel, stop it with `x`, and return with `esc` or by clicking the header.
  - **Grouped runs**: Compact mode collapses consecutive finished calls into one line such as `✓ ran 2 commands, read 3 files · 4.1s`. Click the summary to expand individual calls; active calls remain visible underneath.
  - **Tool output & status labels**: In full or expanded view, output hangs under `⎿` (`\` in ASCII), showing three preview lines followed by `… N more lines`. Zero exit status is omitted in previews and shown as `exit 0` when expanded; non-zero exits mark the row failed with `exit N`. Structured tags describe outcomes in plain words (`timed out`, `signal N`, `cancelled`, `truncated`, `no matches`, `started in background`) so color is never required. Expanded calls also note exact byte truncation (`output truncated by the tool (N bytes omitted)`).
  - **Copying**: `/copy` copies the retained transcript via OSC 52 and the system clipboard command (`copied N lines`). `/copy-command` copies the latest shell command verbatim via OSC 52 without running or expanding anything (`command copy sent`, or confirmed when tmux supports clipboard acknowledgment).
  - **Exit**: Leaving Plasma restores the main terminal screen cleanly.
- **Inline**: Stays on the main terminal screen beneath native scrollback, owning a viewport at the bottom (`layout::inline_height`, one third of terminal height clamped between 6 and 22 rows).
  - At the live prompt, your terminal emulator owns scrolling, search, and raw cell selection.
  - Streaming replies commit progressively line by line without clipping long responses.
  - Press `ctrl+o` to expand or fold uncommitted tool calls in place, `ctrl+l` to re-emit retained history at the current width/display setting, or `/mode fullscreen` for click-to-expand and content-only selection.
  - Press `pageup` with an open session to inspect retained history inside an interactive scroll view (wheel, `pageup`, `pagedown`); press `esc` to return to the live prompt and native mouse behavior.
  - On exit (including `SIGTERM`, `SIGINT`, `SIGHUP`), Plasma erases its inline viewport and parks the cursor on the top cleared row; rows already pushed into terminal scrollback stay there.

All frames use synchronized terminal updates and coalesce stream deltas to at most one draw per 16 ms.

### Viewport layout

Both screen modes share one top-to-bottom stack (`layout::viewport_layout`):

| Region | Contents | Sizing |
| --- | --- | --- |
| Top orb / Agents | Animated plasma orb at the top, plus the live session/subagent/background-shell panel when tasks run (with `in` latest prompt tokens, `out` total output tokens, elapsed time, and `bg` shell indicators). | Up to 10 rows for tasks. |
| Transcript | Fullscreen: scrollable conversation history. Inline: active uncommitted blocks (open turn, newest tool run, blocks held for a pending request). | Remaining viewport height. |
| Request zone | Pending permission prompts or forms rendered inside the composer box with numbered choices (`1`/`a` allow once, `2`/`s` allow always, `3`/`d`/`esc` reject; form choices by digit, `0` cancels). | Up to 10 rows, scrollable (`↑` `↓` `pgup` `pgdn`). |
| Composer | Rounded border (`╭─╮ │ ╰─╯`, ASCII `+-+ \|`) around the draft with a `›` prompt marker (`>` in ASCII). Long pastes (over 800 chars or 10 lines) fold into italic `[pasted text #1 +42 lines]` pills that edit as one token. Top-right border displays retry countdowns (`retrying in 4s · attempt 2 of 8`); bottom-right displays notices (info clears after ~3 s; errors stay until the next prompt or command). | Grows with the draft while preserving borders and status bar. |
| Status bar | Model, context bar (`% used/limit`), `↑in ↓out` tokens, cost, host resource monitor (`cpu`, `ram`, `disk` with micro-meter bars), active goal, directory/branch, running agents, and waiting requests. | Always 1 row at the bottom. |

On short terminals, the tasks panel and request zone shrink before the composer.

## Inline commit rules

`transcript::Renderer::plan` splits inline rendering into committed scrollback rows and live viewport rows. A block commits upward once and is never repainted when:

1. Its turn or tool run is complete (while streaming text commits progressively above the live tail without clipping).
2. It is not the newest tool run (which stays live while sibling calls may still join).
3. No earlier block is still held live.
4. No permission prompt or form is currently pending.

Two actions rewrite history:

- **Session switch**: Clears the viewport, sends `CSI 3 J` to clear scrollback where supported, and prints the newest page (last 50 messages plus the latest turn, with an omission banner if older history exists).
- **`ctrl+l`**: Re-emits all retained blocks at the current terminal width with no omission line (useful after terminal resizes).

During history refreshes, tool calls match by original call ID so fresh reads never overwrite a newer terminal state with a stale one, and rows already written to inline scrollback stay untouched.

## Transcript cards

Assistant replies can embed fenced `ui` blocks containing one JSON object per line for two read-only card layouts: `key-value` and `table`.

````markdown
```ui
{"type":"key-value","title":"Build","items":[{"key":"Checks passed","value":3},{"key":"Ready","value":true}]}
{"type":"table","caption":"Plans","columns":["Plan","Seats"],"rows":[["Free",1],["Team",10]]}
```
````

`title` and `caption` are optional; values may be strings, numbers, booleans, or `null`. Limits: up to 16 facts for `key-value`, or up to 8 columns and 40 rows for `table`. Plasma renders the block once its closing fence arrives, collapsing wide tables into labeled rows on narrow viewports. Invalid JSON, unknown types, or oversized blocks fall back cleanly to raw code fences.

To prompt the model to use cards where helpful, add a short note to `~/.plasma/APPEND.md` (see [settings](settings.md)):

> Use a `ui` card for a short collection of facts (`key-value` with `items: [{key, value}]`) or a comparison (`table` with `columns` and `rows`). Write one complete JSON object per line inside the fence.

## Home

Running `/home` displays active sessions/tasks under **Now** and saved conversations under **Recent** while keeping the composer focused. On an empty draft, press `tab` or arrow keys to select a row and `enter` to open it, or press `esc` / start typing to return to the conversation. Submitting a prompt from Home starts a new session.

## Navigation and status indicators

- **Sessions & children**: `ctrl+s` opens all sessions sorted by latest activity; `ctrl+a` opens child tasks of the current session. Press `enter` on an empty draft to jump into the newest child session, and `esc` to climb back to the parent one level at a time.
- **Activity & attention**: Running tools highlight in the running color with an elapsed clock. Status shows `N agents` while children run, `N waiting` for blocking permissions/questions, and `N questions` for non-blocking inbox questions. If new output arrives while scrolled up or unfocused, `new output` appears until you return to the bottom with focus. When `[tui.terminal] title = true`, pending input sets the terminal title to `plasma · input needed`.
- **Quiet mode**: `/quiet` hides completed background-task notices in the transcript without silencing errors, cancellations, or prompts (status shows `quiet (N hidden)`). `/quiet off` restores them; the toggle resets on exit.
- **Cost & context**: Status displays session cost (`$0.42`) and a 10-cell context bar (`N%` + window size) when the model window is known, with a `│` marker showing the compaction threshold (`[compaction] buffer` or `at`).
- **Host resources**: Status shows right-aligned `cpu`, `ram`, and workspace `disk` availability refreshed every 5 seconds off the render path, using pressure-colored micro-meters (`▁`..`█`).

## Overlays

Overlays stack so only the topmost overlay receives keys; typing filters rows immediately. Every overlay renders fixed-height states for loading, error, empty, and no filter match.

| Overlay | Trigger | Purpose |
| --- | --- | --- |
| sessions | `ctrl+s` | All saved sessions with state, agent, cost, and age (`tab` filters to current directory). |
| models | `ctrl+t` | Available `provider/model` entries; `enter` switches the active session's model. |
| tasks | `ctrl+a`, `/tasks` | Child subagents and background shells of the active session (`enter` opens child session or `ShellView`). |
| questions | `/questions` | Non-blocking agent questions across all sessions. |
| commands | `ctrl+p` | Searchable palette of slash commands and skills. |
| help | `?` (empty draft), `ctrl+g`, `f1`, `/help` | Grouped commands with live keybindings plus fixed keys. |
| settings | `/settings` | Interactive toggles (`screen`, `reasoning`, `theme`, `tools`, `permission mode`, `compact at`, `skills`) saved to `state.toml`/`config.toml`, followed by active session details. |
| theme | **Theme** row in `/settings` or `/theme` | Select active color tier. |
| skills | `/skills` | User-invocable skills with scope, argument hints, and descriptions (also refreshes completion list). |
| mcp servers | `/mcp` | Configured MCP servers; `enter` connects/disconnects, plus add/edit/delete/import/OAuth keys. |
| search | `/search` | Case-insensitive literal search across retained session history (including folded tool I/O, excluding hidden reasoning). `up`/`down` cycle hits, `pgup`/`pgdn` scroll, and `enter` jumps to the block in fullscreen (`/return` pops the 32-entry jump stack). Read-only in inline mode. |
| integrations | `/connect`, `/login` | Provider login and custom OpenAI-compatible gateway setup. |
| btw | `/btw <question>` | Side question overlay whose answer stays out of session history. |

Typing `/` opens fuzzy slash-command and skill completion (e.g. `/toolkit`, `/toolkit:brainstorm`, `/brainstorm`); unknown leading `/paths` submit untouched as regular text. Typing `@` opens the mention popup for custom agent types and workspace files (selected files attach as `file://` while keeping `@path` in text). Inside popups, `tab` accepts, `esc` dismisses, and `enter` accepts mentions or completes and runs leading slash commands.

Input priority (`keys::KeyState::dispatch`): pending leader chord, active popup, pending permission/form request, active overlay or `ShellView`, then global keys and composer editing.

## Question inbox

A `question` tool call with `blocking: false` posts to the inbox without interrupting your draft or focus (`N questions` appears in status). Open `/questions` to list open questions oldest first with age and status (`waits` or `stale`). Press `enter` to answer a question inside the request zone from any session (`esc` returns it to the inbox keeping partial input), or `d` to dismiss. Stale questions can only be dismissed. Answers route by question ID back to the originating session.

## Skill invocations

Submitting `/name args` keeps your typed command in the transcript with a live `Loading skill /name…` line beneath it that updates in place to loaded, failed, or cancelled. Expanded skill instructions stay collapsed until clicked or expanded.

## Reasoning toggle

`ctrl+x t` (`session.toggle.thinking`) toggles reasoning visibility for the current session only (kept in memory until exit). `[tui.session] thinking` (`show` or `hide`) sets the initial default for newly opened sessions. When hidden, status shows `reasoning off`. Because the toggle changes rendering only, press `ctrl+l` in inline mode to redraw already-committed blocks.

## Narrow terminals

Status rendering uses one breakpoint (`NARROW_WIDTH = 60`, `layout::fitted_segments`):

1. Below 60 columns, only primary fields remain: model, `N waiting`, active goal, and connection/`new output` indicators (plus compact resource indicators only if space allows). At 60 columns and above, all fields participate.
2. When a line overflows, secondary segments drop in order: disk, RAM, CPU, tokens (`↑in ↓out`), cost, directory/branch, agents, then `reasoning off`.
3. Active goals stay primary (`goal`, `goal paused (reason)`, `goal done` plus dimmed goal text), shortening text and pause reason before dropping. Model always stays visible.
4. If primary fields still exceed width, the row clips cleanly with an overflow marker (`→` or `>`).

Status lines and code lines never wrap (code clips with the overflow marker). Prose wraps cleanly at grapheme boundaries so multi-byte CJK characters and emoji clusters never split.
