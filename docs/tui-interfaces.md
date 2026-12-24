# The terminal interface

`crates/plasma-tui` handles terminal I/O, input dispatch, layout, rendering, and host stats; `crates/plasma-tui-core` runs the pure `AppState` reducer.

## Screen modes

Run in fullscreen or inline mode via `[tui.terminal] screen`, `--inline`, or the **Screen** toggle in `/settings` at runtime (see [settings](settings.md)). Both modes show an animated plasma orb header that scales down on narrow or short terminals. The orb moves for 10 seconds after launch, the last key, paste, scroll or click, or regained focus, then holds its frame until the next one. It stays still in the `mono` color tier (including `NO_COLOR`) and with motion off. In inline mode, the orb stops animating once the banner becomes part of native scrollback.

Tool output defaults to `compact` in `/settings` across both modes: finished tool calls render as a single clean header, while active calls display their live state and elapsed clock. Each failed call adds one row under the header with its command, `exit N` (or `timed out`, `signal N`) and its first error line, such as `⎿ $ cargo check  exit 101  error[E0308]: mismatched types`. At most three such rows show, followed by `+N more`. Commands you type yourself in shell mode (`!` and `&`) keep their output preview. Switch to `full` in `/settings` to show previews by default.

- **Fullscreen (default)**: Uses the terminal's alternate screen.
  - **Scrolling and selection**: The composer and status bar stay pinned at the bottom while only the transcript scrolls above them, following live output automatically. Scroll with the mouse wheel / trackpad or `pageup` and `pagedown` (wheel events also scroll the hovered overlay, popup, agents panel, or `ShellView`); while scrolled back, the top composer border displays `↓ N rows below  latest (end)` and incoming chunks keep your viewport stable. Drag across transcript or draft text to highlight and copy content via OSC 52 without borders, gutters, or chrome (hold `Shift` or `Option` for native terminal selection). Wrapped rows cache per width and message revision so frames re-wrap only changed items.
  - **Expand/fold**: Press `ctrl+o` to expand or fold tool call details across the transcript. At the bottom of the transcript, expanding keeps the newest call's header on screen, and folding returns to the latest output. Expanding or folding never counts as `new output`.
  - **Background shell viewer**: Running background shell commands appear in the anchored tasks panel with distinct shell visuals (pulsing spinner, `$` prefix with shimmering command text, and `bg` badge). Opening a shell row from the tasks panel or `/tasks` enters the live `ShellView` stream viewer to read the full command and follow streaming output from the task log tail (up to 512 KiB). See [Tasks panel and background shell viewer](cheatsheet.md#tasks-panel-and-background-shell-viewer) for keys.
  - **Grouped runs**: Compact mode collapses consecutive finished calls into one line such as `● ran 2 commands, read 3 files  4.1s`. Press `ctrl+o` to expand individual calls; active calls remain visible underneath.
  - **Tool output & status labels**: In full or expanded view, output hangs under `⎿` (`\` in ASCII), showing three preview lines followed by `… N more lines`. Zero exit status is omitted in previews and shown as `exit 0` when expanded; non-zero exits mark the row failed with `exit N`. Structured tags describe outcomes in plain words (`timed out`, `signal N`, `cancelled`, `truncated`, `no matches`, `started in background`) so color is never required. Expanded calls also note exact byte truncation (`output truncated by the tool (N bytes omitted)`).
  - **Exit**: Leaving Plasma restores the main terminal screen cleanly.
- **Inline**: Stays on the main terminal screen beneath native scrollback, owning a viewport at the bottom. Its base height is one third of the terminal, bounded to 6–22 rows when space permits. It grows for the subagent list according to the **subagent rows** setting, without hiding the prompt or footer.
  - At the live prompt, your terminal emulator owns scrolling, search, and raw cell selection.
  - Streaming replies commit progressively line by line without clipping long responses.
  - Press `ctrl+o` to expand or fold uncommitted tool calls in place, `ctrl+l` to redraw the live screen, or switch **Screen** to `fullscreen` in `/settings`.
  - Press `pageup` with an open session to inspect retained history inside an interactive scroll view (mouse wheel / trackpad, `pageup`, `pagedown`); press `esc` to return to the live prompt.
  - On exit (including `SIGTERM`, `SIGINT`, `SIGHUP`), Plasma erases its inline viewport and parks the cursor on the top cleared row; rows already pushed into terminal scrollback stay there.

All frames use synchronized terminal updates and coalesce stream deltas to at most one draw per 16 ms.

### Viewport layout

Both screen modes share one top-to-bottom stack (`layout::viewport_with_pending`):

| Region | Contents | Sizing |
| --- | --- | --- |
| Transcript / Top orb | Animated plasma orb banner at the top of the conversation. Fullscreen: scrollable conversation history. Inline: active uncommitted blocks (open turn, newest tool run, blocks held for a pending request). | Remaining viewport height. |
| Request zone | Pending agent questions and forms rendered inside the composer box with numbered choices (see [Questions and forms](cheatsheet.md#questions-and-forms-in-the-composer-box)). | Up to 10 rows, scrollable. |
| Composer | Rounded border (`╭─╮ │ ╰─╯`, ASCII `+-+ \|`) around the draft with a `›` prompt marker (`>` in ASCII). Long pastes (over 800 chars or 10 lines) fold into italic `[pasted text #1 +42 lines]` pills that edit as one token. Top-right border answers a manual retry, and displays the retry countdown (`retrying in 4s · attempt 2 of 8`) when the live row is hidden or too narrow for it; bottom-right displays notices (info clears after ~3 s; errors stay until the next prompt or command). | Grows with the draft while preserving borders and status bar. |
| Tasks panel | Anchored live subagent and background-shell list below the composer when tasks run (with `in` latest prompt tokens, `out` total output tokens, elapsed time, and `bg` shell indicators). | Controlled by `subagent rows` (default `10`, or `fit`). |
| Status bar | Model and effort, context (`20% 40k/200k` or `ctx 20%`), cost, directory/branch, running subagents (`N subagent(s)`), background shells (`N bg`), waiting requests/questions, connection/`new output`, `calls expanded`, resource governor (`gov on` / `gov N run M queued ...`), right-aligned host stats (`cpu 42%`, `ram 68%`, `disk 39G free`), and active goal. | Always 1 row at the bottom. |

On short terminals, the tasks panel and request zone shrink before the composer.

## Inline commit rules

`transcript::Renderer::plan` splits inline rendering into committed scrollback rows and live viewport rows. A block commits upward once and is never repainted when:

1. Its turn or tool run is complete (while streaming text commits progressively above the live tail without clipping).
2. It is not the newest tool run (which stays live while sibling calls may still join).
3. No earlier block is still held live.
4. No form or question is currently pending.

Two actions refresh the inline screen:

- **Session switch**: Starts a fresh viewport without clearing native scrollback and prints the full history.
- **`ctrl+l`**: Redraws committed output in place if all its rows are still on screen and the terminal has not resized since they were written. Otherwise, redraws only the live area, leaving shell and transcript history untouched.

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

Running `/home` displays active sessions and tasks under **Now** and saved conversations under **Recent** while keeping the composer focused. Selecting a row opens that session or task; submitting a prompt from Home starts a new session. See [Home](cheatsheet.md#home) for navigation keys.

## Navigation and status indicators

- **Sessions & children**: `/resume` (`ctrl+s`) opens all sessions sorted by latest activity; `/tasks` (`ctrl+a`) lists tasks across the active session's full tree (including nested subagents and background shells). Starting from an empty draft jumps into the newest active child session, and stepping back from an idle child climbs to its parent one level at a time (see [Global keys](cheatsheet.md#global-keys) and [Overlays](cheatsheet.md#overlays)). Reopening a session also hydrates its persisted checklist (`SessionInfo.todos`) from the root session log.
- **Activity & attention**: Running tools highlight in the running color with an elapsed clock. The live row says what the turn is doing: `starting`, `waiting for <provider>`, `thinking`, `writing`, `preparing <tool>`, `running <tool>`, `waiting for you` or `compacting`, or a short model-written phrase when `activity = true`. While a failed call waits for its next attempt it shows the retry countdown and the reason. Its clock counts from the prompt, or from the start of the turn for `/compact` and turns woken by background work. After 10 s without output and with no tool running it adds `no output for Ns`. When the turn ends, a faint closing line such as `● 41s · 6 tools` keeps the row until the next prompt; it is hidden while an overlay or question is open, or when the draft needs the space. Status shows `N subagent` / `N subagents` while children run, `N bg` for active background shells, `N waiting` for blocking questions/forms, and `N question` / `N questions` for non-blocking inbox questions. If new output arrives while scrolled up or unfocused, `new output` appears until you return to the bottom with focus. When `[tui.terminal] title = true`, pending input sets the terminal title to `plasma · input needed`.
- **Cost & context**: Status displays session cost (`$0.42`) and plain context usage (`20% 40k/200k`, or `ctx 20%` below 60 columns) when the model window is known, shifting to `Warning` above 70% and `Error` above 90%.
- **Host resources**: Status shows right-aligned `cpu 42%`, `ram 68%`, and workspace `disk 39G free` (bare `39G free` when narrow) refreshed every 5 seconds off the render path, with pressure-colored values.
- **Resource governor**: When `[resources]` is enabled, status shows `gov on` while idle, `gov N run <used>/<limit>` while governed commands run, and `gov [N run ]M queued <used>/<limit>` when commands are waiting on memory, CPU, or process budgets (collapsing to `gov N run` or `M queued` below 60 columns).

## Overlays

Overlays stack so only the topmost overlay receives keys; typing filters rows immediately. Every overlay renders fixed-height states for loading, error, empty, and no filter match. See [Overlays](cheatsheet.md#overlays) for navigation and row action keys.

| Overlay | Trigger | Purpose |
| --- | --- | --- |
| sessions | `ctrl+s` | All saved sessions with state, agent, cost, and age, with current-directory filtering and resume actions. |
| models | `ctrl+t` | Available `provider/model` entries for switching the active session's model. |
| tasks | `ctrl+a`, `/tasks` | Subagents and background shells across the active session tree (open child session or `ShellView`, stop with `x`, or restart finished subagents). |
| questions | `/questions` | Unanswered agent questions across sessions. |
| commands | `ctrl+p` | Searchable palette of slash commands and skills. |
| help | `?` (empty draft), `ctrl+g`, `f1`, `/help` | Grouped commands with live keybindings plus fixed keys. |
| settings | `/settings` | Interactive controls (`screen`, `reasoning`, `theme`, `motion`, `tool calls`, `subagent rows`, `[skills]`, `compact at`, and `[resources]` governor/memory/CPU budgets) saved to `state.toml` or `config.toml` (sandbox resource changes stay session-only), followed by active session details. |
| theme | **Theme** row in `/settings` | Select active color tier. |
| motion | **motion** row in `/settings` | Turn animation `on` or `off`. Off keeps the orb and caret still, shows a fixed running mark without shimmer, and updates clocks once a second. |
| skills | `/skills` | User-invocable skills with scope, argument hints, and descriptions (also refreshes completion list). |
| mcp servers | `/mcp` | Configured MCP servers for connecting/disconnecting, adding, editing, deleting, and OAuth login. |
| integrations | `/connect` | Provider login and custom OpenAI-, Anthropic-, and Gemini-compatible gateway setup. |

Typing `/` opens fuzzy slash-command and skill completion (e.g. `/toolkit`, `/toolkit:brainstorm`, `/brainstorm`); unknown leading `/paths` submit untouched as regular text. Typing `@` opens the mention popup for custom agent types and workspace files (selected files attach by absolute path while keeping `@path` in text). See [Popups](cheatsheet.md#popups) for popup keys.

Input priority (`keys::KeyState::dispatch`): pending leader chord, active popup, pending form/question request, active overlay or `ShellView`, then global keys and composer editing.

## Question inbox

A blocking question waits for a form reply, not a chat message. There is no timer on your answer. If the turn stops or Plasma restarts before you reply, open `/questions` to answer later. A late reply goes to the session; it does not restart the interrupted tool call. A question posted with `blocking: false` goes straight to the inbox without taking focus.

Open `/questions` to inspect, answer, or dismiss pending questions without losing your composer draft (see [Overlays](cheatsheet.md#overlays) and [Questions and forms](cheatsheet.md#questions-and-forms-in-the-composer-box)). Dismissing a question does not grant permission.

## Skill invocations

Submitting `/name args` keeps your typed command in the transcript with a live `Loading skill /name…` line beneath it that updates in place to loaded, failed, or cancelled. Expanded skill instructions stay collapsed until expanded (`ctrl+o`).

## Reasoning toggle

`ctrl+x t` (`session.toggle.thinking`) toggles reasoning visibility for the current session only (kept in memory until exit, and reflected under **reasoning here** in `/settings`). `[tui.session] thinking` (`show` or `hide`) sets the initial default for newly opened sessions. In inline mode, `ctrl+l` can redraw committed blocks that still fit on screen; it does not change native scrollback.

## Narrow terminals

Status rendering uses one breakpoint (`NARROW_WIDTH = 60`, `layout::fitted_segments`):

1. Below 60 columns, effort, cost, directory/branch, and `calls expanded` are omitted. Primary fields remain (`Model` without its `<provider>/` prefix, `N subagent(s)`, `N bg`, `N waiting`, `N question(s)`, connection/`new output`, `M queued` when the resource governor has queued commands, and active goal), along with compact `ctx N%`, host `cpu`/`ram`/bare disk (`39G free`), and `gov on` / `gov N run` when space permits. At 60 columns and above, all fields participate.
2. When a line overflows, non-primary segments drop in order: disk, RAM, CPU, idle governor (`gov on`), directory/branch, active governor (`gov N run`), context, cost, effort, then `calls expanded`.
3. Active goals stay primary (`goal active` while active or paused). Completed goals leave the footer and stay in `/goal` details and history.
4. If primary fields still exceed width, the model segment trims or drops before other primary fields (keeping goal, subagents, and queued governor counts last), and any remaining overflow clips cleanly with the overflow marker (`→` or `>`).

Status lines and code lines never wrap (code clips with the overflow marker). Prose wraps cleanly at grapheme boundaries so multi-byte CJK characters and emoji clusters never split.
