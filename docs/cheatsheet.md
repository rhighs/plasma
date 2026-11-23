# Cheatsheet

Every key and slash command the Rust TUI implements. This page is built from two sources:

- `crates/plasma-tui/src/keys.rs`: the default chords (`KeyMap::default`), the ids that rebind them (`BINDINGS`), and the fixed keys of each surface.
- `crates/plasma-tui/keybind-manifest.json`: the committed keybind manifest. The `cheatsheet` tests in `crates/plasma-tui/tests/keys.rs` (`cargo test -p plasma-tui --test keys`) check this page against it.

The manifest lists 257 ids, because keybinds written for earlier clients must still load. The Rust client binds 18 of them. The other ids parse and are ignored. See [Ids this client does not bind](#ids-this-client-does-not-bind).

## Reading this page

- Modifiers are joined with `+`. A sequence is two keys separated by a space: `ctrl+x t` means press `ctrl+x`, release it, then press `t`.
- The **client default** is what the Rust client binds when `[tui.keybinds]` has no override. The manifest also has a default for each id. For most ids the two are different, because the manifest defaults belong to the earlier client. Only the client default applies.
- Rebind an id under `[tui.keybinds]` in `~/.plasma/config.toml`. The client only reads it. See [settings](settings.md#tui).

  ```toml
  [tui.keybinds]
  "session.list" = "ctrl+o"
  "workflow.stop" = "x"
  "session.toggle.thinking" = "<leader>r"
  "model.list" = "none"
  ```

  A value is one chord, a comma-separated list (the first chord that parses is used), `"none"`, or `false`. `"none"` and `false` unbind the default. A chord that does not parse leaves the id unbound. Unsupported modifier words such as `alt` or `meta` in any configured alternative are an error, even after a usable chord, never a bare-key binding.
- Override limits in v1:
  - `session.toggle.thinking` is the only id that accepts a `<leader>` sequence. `leader` (default `ctrl+x`) only sets the first key of that sequence.
  - `session.interrupt`, `session.page.up` and `session.page.down` take a plain key or a `ctrl+` chord.
  - The other global ids take one `ctrl+` chord. A plain key or a `<leader>` sequence for them parses but never fires.
  - The workflow ids take a plain key or a `ctrl+` chord, active only inside the workflow surfaces.

## Rebindable keys

| Client default | Action | Keybind id | Manifest default |
|---|---|---|---|
| `ctrl+x t` | Show or hide reasoning for this session | `session.toggle.thinking` | `<leader>shift+t` |
| `esc` | Interrupt the running turn (see [Global keys](#global-keys)) | `session.interrupt` | `esc` |
| `ctrl+b` | Move the session's running foreground tools to the background | `session.background` | `ctrl+b` |
| `ctrl+s` | Sessions overlay | `session.list` | `<leader>l` |
| `ctrl+t` | Models overlay | `model.list` | `<leader>m` |
| `ctrl+p` | Commands overlay (palette) | `command.palette.show` | `ctrl+p` |
| `ctrl+a` | Tasks overlay: children of this session (`/tasks`) | `agents.focus` | `<leader>o` |
| `ctrl+w` | Workflows overlay: runs across sessions | `workflow.list` | `ctrl+w` |
| `ctrl+g` | Help sheet | `help.show` | `f1` |
| `ctrl+r` | Retry the newest rejected prompt | `session.retry` | `<leader>shift+r` |
| `ctrl+o` | Expand every tool call in the transcript; again to fold them back. Fullscreen re-renders in place; in `--inline` it applies to calls not yet printed | `transcript.expand` | `none` |
| `pageup` | Scroll the fullscreen transcript one page toward older output | `session.page.up` | `pageup,ctrl+alt+b` |
| `pagedown` | Scroll the fullscreen transcript one page toward newer output | `session.page.down` | `pagedown,ctrl+alt+f` |
| `p` | Pause or resume the run (progress view) | `workflow.pause` | `p` |
| `s` | Stop the run (progress view) | `workflow.stop` | `s` |
| `r` | Restart the selected agent (progress view) | `workflow.restart` | `r` |
| `w` | Save the run's script (progress view) | `workflow.save` | `w` |
| `f` | Cycle the status filter (progress view) | `workflow.filter` | `f` |
| `a` | Saved approvals (progress view; in the workflow list only when rebound to a `ctrl` chord, or use `/approvals`) | `workflow.approvals` | `a` |
| `ctrl+x` | First key of a `<leader>` sequence | `leader` | `ctrl+x` |

`ctrl+m`, `ctrl+enter` and `shift+enter` send the same byte as `enter` in most terminals. Without the Kitty keyboard protocol (`terminal.kitty_keyboard`, probed at startup) they submit the draft, so no default uses them: the models overlay is `ctrl+t`, and `alt+enter` or `ctrl+j` inserts a newline everywhere.

## Global keys

These keys are fixed. They apply when no popup, request, workflow surface or overlay is open.

| Key | Action |
|---|---|
| `enter` | Submit the draft. On an empty draft, open the newest child session. |
| `alt+enter`, `ctrl+j` | Insert a newline. `shift+enter` too, where the terminal reports it apart from `enter`. |
| `ctrl+c` | Clear the draft without interrupting or quitting, even while a turn is running. |
| `ctrl+u` | Clear the draft. |
| `ctrl+a` | With text in the draft, select all of it; `backspace` or `delete` then erases it and typing replaces it. On an empty draft it opens the tasks overlay. |
| `ctrl+l` | Write the transcript again at the current width. |
| `esc` | Interrupt a running turn by default. When idle, leave shell mode if the draft is empty, otherwise return to the parent session. In a child session opened from its parent, `esc` returns to the parent even while the child runs; `/interrupt` stops it. Popups and overlays close first. |
| `!` (empty draft) | Toggle shell mode. Submit a command normally, or start it directly as a background task with `& command` in shell mode. |
| `?` (empty draft), `f1` | Help sheet. |
| `↑` `↓` `←` `→` `home` `end` | Move the cursor. `↑` on the first line and `↓` on the last line step through submitted prompts instead. |
| `shift+` arrows, `shift+home`, `shift+end` | Extend the selection. |
| `alt+↑` / `alt+↓` | Previous / next submitted prompt. |
| `backspace`, `delete` | Delete backward / forward. |
| `tab` | Insert a tab. |

A bracketed paste is inserted as text. Its control bytes are removed, so a paste cannot submit, approve or launch anything. A paste over 800 characters or 10 lines shows as one placeholder, `[Pasted text #1 +42 lines]` (or `+1200 chars` for one long line): backspace and delete remove it whole, the cursor steps over it, and the prompt sends the full text. History keeps the placeholder, and a recalled prompt sends the full text again.

## Agents panel

While subagents run, a panel under the prompt lists the session's agents as a tree. On an empty draft `↓` selects a row; `↑` `↓` move, `enter` opens that agent's session and `esc` or typing leaves the panel. With a row selected:

| Key | Action |
|---|---|
| `x` | Ask to stop the selected subagent. |
| `X` | Ask to stop every subagent of the session that has not finished, queued ones too. |
| `y` | Confirm the question; any other key keeps the agents running. |

A stop cancels the task on the server. The row reads from the task's own state: `queued` while it waits for a place under `[agents] max_concurrent` or for the session's current work, `blocked`, `needs you` (with `· enter` on the selected row) while it waits for your answer in its own session, and `stopped` for a cancelled agent still shown because you are inside its session. A finished agent leaves the panel. An attached (`resumed`) session is not stopped from here.

## Home

`/home` shows the home from any session; `plasma` itself always starts a new conversation. The composer is focused, so typing and `enter` start a new session. With an empty draft:

| Key | Action |
|---|---|
| `tab`, `↓` | Select the next row of the panels: Now, then Recent, then Stems. The first press selects the first row. |
| `shift+tab`, `↑` | Select the previous row. The first press selects the last row. |
| `enter` | Open the selected row: a session (a task row opens its agent's session), a workflow run's progress view, or the stem list on that stem. |
| `esc` | Return to the conversation. |
| any character | Type into the composer and return to the conversation. |

With a draft, these keys edit it as usual. See [the home](tui-interfaces.md#home).

## The cascade keyword

The whole word `cascade`, in any case, draws as a rainbow, one hue per letter, in the composer as you type and in your prompt rows. It means the turn is opted in to model-written workflows (see [workflows](workflows.md#cascade)); `cascading` and `cascade_x` do not match. Truecolor uses a smooth hue ramp, 256 and 16 colours the nearest palette entries, and `NO_COLOR` bold and underline.

A `workflow` tool call asks first: the ask lists the workflow's name, description, phases, path and script hash on their own rows. The call's row shows the run's name and id; a click on the row opens its progress view; `ctrl+w` and `/workflows` reach the same view (transcript rows have no keyboard selection). When the run ends or a restart pauses it, a one-row note follows, such as `cascade · review finished · 4/4 agents · $0.31`.

## Prompt delivery

Prompts steer by default and the composer border shows nothing for it. After `/delivery queue`, the border shows the queue mode and, when space permits, the command to switch back. `/delivery queue` queues future prompts for a later turn; `/delivery steer` restores the default, which steers the next model step while work is running. Changing the mode does not change prompts already accepted by the server. Both commands are available through the command palette.

Pending prompts appear above the input: up to two previews, then a count of additional prompts. `/pending` opens their full text and attachment details. Compact terminals collapse the stack while retaining the working indicator, input, status and a transcript row. Submitting and preparing prompts have a small animated marker; `NO_COLOR` keeps it static. Prompt text itself never animates.

`Submitting` means no acknowledgment yet; `Checking delivery` means the outcome needs reconciliation, not a safe automatic resend. `Steer next step`, `Queued next turn` and `Preparing` mean accepted but not yet included in a model step. Included prompts leave the stack rather than gaining a duplicate transcript entry, labeled `You`.

Editing, withdrawing or changing the delivery of an already accepted prompt is not available: the server does not expose those operations. Use a new correction prompt instead. On reconnect, receipt checks recover known pending prompts and persisted user messages; a remote queued prompt with neither a retained event nor a persisted message cannot be discovered because the server has no inbox-list operation.

## Mouse

Only the fullscreen screen reports the mouse. Inline mode leaves the wheel, selection and copy to the terminal, so it has no click-to-expand and cannot keep borders out of a copy: the terminal selects raw cells. Fullscreen, the default, selects content only. In inline mode `ctrl+o` expands the calls that are not printed yet and says so, because a call already printed to the scrollback cannot be redrawn.

| Input | Action |
|---|---|
| click a tool call | Expand that call in place: the whole command, its output or its diff with context. Click again to collapse it. Other calls keep their state. |
| click `+N more` | List every call of a long tool run. Click the closing row to fold it again. |
| click a finished subagent | Show its whole result. Click again to collapse it. |
| wheel | Scroll the transcript. |
| drag | Select text; the release copies it. Only content is selectable: a drag stays inside the transcript or the composer text where it started, and the composer's border, its marker, the transcript gutter and row marks, the status row and popups are never highlighted or copied. A press on one of them starts no selection (a click there still expands a tool call). A wrapped draft copies back as the line you typed. |

## Popups

`/` at the start of a word opens the slash-command popup, also in the middle of a draft; a recognized command is drawn in its own colour, but only a draft that starts with it runs. Names match by letters in order (`/mdl` finds `/models`) and tolerate a typo, one edit up to four characters and two beyond (`/sesions` finds `/sessions`), ranked after the in-order matches. After `/<command> ` the same popup completes that command's argument from state the client already holds, capped at 50: provider/model ids for `/models`, the model's levels for `/effort`, session titles for `/sessions`, skill names for `/skills`, and the fixed values of `/theme`, `/delivery`, `/stem`, `/mode`, `/export`, `/quiet`, `/fast`, `/review`, `/goal`, `/mcp` and `/aclp`. `@` at the start of a word opens the mention popup: agents, configured references and files in the location. A picked file is attached to the prompt while its `@path` stays in the text.

| Key | Action |
|---|---|
| `tab` | Accept the selected item. |
| `enter` | Complete and run the highlighted leading slash command. In the mention popup, accept the selected item without sending. |
| `esc` | Dismiss without interrupting. |
| `ctrl+c` | Clear the draft and dismiss. |
| `↑` / `↓` | Previous / next item. |
| `←` `→` `home` `end` `backspace` `delete`, typing | Edit the draft. The popup filters as you type. |

## Requests in the composer box

A pending permission or form takes the composer box's place until it is answered; the draft is kept. For half a second after a request appears, and while typing continues, the answer keys and `enter` are held: letters, digits and editing keys go to the draft, `esc` and `ctrl+c` still answer, and the rest does nothing, so text typed ahead never answers it. Pause, then answer.

| Key | Permission request | Form |
|---|---|---|
| `1`, `a` | Allow once | `1`–`9` pick that numbered choice of the focused field; a single question submits with its pick. While a custom answer is typed, digits are text |
| `2`, `s` | Allow always | — |
| `3`, `d`, `esc`, `ctrl+c` | Reject | `0` (on a choice with no custom answer typed), `esc` and `ctrl+c` cancel |
| `↑` `↓` `pgup` `pgdn` | Scroll a long request | `↑` / `↓` previous / next field |
| `enter` | — | Submit; a focused choice nobody picked answers with the option the arrow points at |
| `tab` / `shift+tab` | — | Next / previous field |
| `←` / `→` | — | Move between the options of a choice; a single choice selects the option it lands on |
| `space` | — | Toggle a checkbox, pick or cycle a single choice, add or remove the highlighted option of a multiselect, or type a space in free text |

A permission or form raised by a subagent of the active session appears here too, marked with the subagent's session, and is answered from the parent view. A form taller than the box keeps the focused field and the key hints in view, and "N more waiting" counts only the requests this view can answer.

## Overlays

Sessions, models, agents, tasks, commands, skills, MCP servers, integrations, themes, settings, approvals, the `/btw` answer and help:

| Key | Action |
|---|---|
| `enter` | Open or select the row. |
| `esc` | Close the overlay. |
| `↑` / `↓`, `pgup` / `pgdn` | Move the selection. |
| typing, `backspace` | Filter the rows. |

The `/search` view takes typed text as the query, `up` / `down` for the next and previous hit (they wrap), `pgup` / `pgdn` to scroll the hit, and `enter` to jump to it in fullscreen; `/return` goes back to where the jump started.

The `/inspect` overlay uses `left` / `right` or `tab` / `shift+tab` to cycle tabs, `up` / `down` to scroll the active tab's rows, and `esc` to close.

## Workflow surfaces

Workflow list (`ctrl+w` or `/workflows`):

| Key | Action |
|---|---|
| `enter` | Open a run's progress view, or launch the selected definition. |
| `↑` `↓`, `pgup` `pgdn` | Move the selection. |
| typing, `backspace` | Filter. Every letter goes to the filter; to stop a run, open it and press `s`. |
| `esc` | Back. |

Progress view:

| Key | Action |
|---|---|
| `↑` `↓`, `k` `j` | Select a phase or an agent. On the agent detail, scroll it. |
| `pgup` / `pgdn` | Move five rows, or scroll the agent detail ten rows. |
| `enter` | Drill down: phase, then agent detail. On the agent detail, return to its phase. |
| `p` | Pause, or resume a paused or waiting run. |
| `s` | Stop the run. |
| `r` | Restart the selected agent. |
| `w` | Save the run's script. |
| `f` | Cycle the filter: all, running, waiting, failed, done. |
| `a` | Saved approvals. |
| `esc` | Back one level. |

Launch approval dialog: `o` once, `a` always, `d` deny, `esc` back. `↑` `↓`, `k` `j`, `pgup` `pgdn` scroll the phases and the whole script; the digest and the answers stay on the bottom row.

Save dialog: type the name, `tab` switches between project and personal scope, `enter` saves, `esc` goes back.

Saved approvals: `↑` `↓` or `k` `j` move, `x` or `d` revokes, `esc` goes back.

## Slash commands

Only a draft that starts with a known `/name` runs a command; `new` typed as a word is a prompt. `/` at the start of a word opens fuzzy completion over every name below plus the server's own commands, and `/help` (or `f1`, `ctrl+g`, `?` on an empty draft) opens the same list grouped, with the live chord of each command. Each action is listed once: `/theme` and `/mode` still run when typed, but only `/settings`, which holds both, is listed, and the server's `login` is left out because `/connect` replaces it. A command that switches a mode shows its current state in its completion row (`/fast on`, `/effort high`, `/models provider/model`, `/goal` with its text), read from the same session state as the footer. An unknown `/name` submits as a prompt, so absolute paths work too. Server commands that are not listed here (MCP prompts, commands from `command(s)/` directories and plugin commands, as `GET /api/command` lists them) run on the server.

The tables below are generated from the command manifest in `crates/plasma-tui-core/src/commands.rs`, one row for every command discovery offers. Regenerate them with `PLASMA_UPDATE_CHEATSHEET=1 cargo test -p plasma-tui-core --test commands`; the same test fails when they drift.

<!-- commands:start (generated from crates/plasma-tui-core/src/commands.rs) -->

### App

| Command | Key | Source | What it does |
|---|---|---|---|
| `/help` | `ctrl+g` | client | Show every command and key. |
| `/exit` |  | client | Quit the client. |
| `/quiet [on\|off]` |  | client | Hide the notes of successful background tasks; approvals, questions and failures stay. |
| `/settings` |  | client | Client settings, saved to state.toml; skills and compact at save to config.toml. |

### Session

| Command | Key | Source | What it does |
|---|---|---|---|
| `/search` |  | client | Search retained history in a read-only view; enter jumps to the match in fullscreen. |
| `/return` |  | client | Scroll back to where the last search jump started. |
| `/new` |  | client | Start a new session with the next prompt. |
| `/home` |  | client | Show the home: what runs, what ran lately and the stems; the next prompt starts a new session. |
| `/sessions` | `ctrl+s` | client | Open a session; r opens and retries it; tab limits the list to this directory. |
| `/rename [title]` |  | client | Rename the session; without a title the server writes one. |
| `/fork` |  | client | Copy the session into a new one and switch to it. |
| `/export [md\|json]` |  | client | Write the transcript to a file in the temporary directory. |
| `/cd <directory>` |  | client | Move the session to another directory; before a session, switch the location. |
| `/tasks` | `ctrl+a` | client | Open a child session: a task, subagent or teammate. |

### Conversation

| Command | Key | Source | What it does |
|---|---|---|---|
| `/delivery [steer\|queue]` |  | client | Choose delivery for future prompts. |
| `/pending` |  | client | Show pending prompt details. |
| `/recover-draft` |  | client | Recover a rejected draft without sending it. |
| `/copy-command` |  | client | Copy the newest shell command to the clipboard as text; nothing runs. |
| `/goal [text\|status\|clear\|pause\|resume]` |  | client | Show, set, clear, pause or resume the session goal. |
| `/btw <question>` |  | client | Ask a side question; the answer is not added to the session. |
| `/undo` |  | client | Take back the last prompt and put its text in the draft. |
| `/redo` |  | client | Drop the staged undo and restore the history. |
| `/diff` |  | client | List the files the session changed. |
| `/compact` |  | client | Summarise the history to free context. |
| `/interrupt` |  | client | Interrupt the running turn of this session. |
| `/retry` |  | client | Retry a step that is waiting out its backoff now. |
| `/review [commit\|branch\|pr]` |  | server | Review changes; defaults to uncommitted changes. |
| `/init` |  | server | Guided AGENTS.md setup. |

### Model

| Command | Key | Source | What it does |
|---|---|---|---|
| `/models [provider/model]` | `ctrl+t` | client | Switch the session's model. |
| `/effort [level]` |  | client | Pick the reasoning effort for the session's model. |
| `/fast [on\|off]` |  | client | Use the GPT priority tier for the session: faster, costs more; toggles without an argument. |

### Tools and integrations

| Command | Key | Source | What it does |
|---|---|---|---|
| `/skills` |  | client | Browse skills; enter starts its /name in the draft. |
| `/inspect` |  | client | Inspect session usage, context and integrations. |
| `/mcp [add\|import\|remove\|login\|logout <name>]` |  | client | MCP servers: enter connects or disconnects, a adds, e edits, d deletes, i imports, l logs in, x logs out. |
| `/stem [new]` |  | client | Stems: scheduled agents; enter opens the latest run, n germinates, r runs, p pauses, m sets the model, d deletes. |
| `/aclp [add\|remove <name>\|enable\|disable\|test <name>\|recent]` |  | client | ACLP servers: a adds, d deletes, t tests, e toggles, enter shows what one did this session. |
| `/connect [provider [key\|code]]` |  | client | Log in to a provider: ChatGPT, an API key or a custom OpenAI-compatible URL. |

### Workflows

| Command | Key | Source | What it does |
|---|---|---|---|
| `/workflows` | `ctrl+w` | client | Workflow runs across sessions and launchable definitions. |
| `/approvals` |  | client | Saved workflow launch approvals. |

<!-- commands:end -->

Notes:

- `/new` leaves the session; the next prompt creates one with the previous agent and the shared model selection (or `model` in `config.toml`). Server data is never deleted.
- `/settings` and `/theme` write the `settings` object under `preferences` in `state.toml` (`$XDG_STATE_HOME/plasma/state.toml`); `config.toml` stays read-only. A `--screen` flag still wins over the stored screen.
- `/sessions` lists every session of every directory, newest first, with its directory (`~` for home, cut in the middle when long); `tab` limits the list to the current directory and back, and the filter matches directory text too. Picking a session from another directory moves the client to that directory (the footer, file mentions and tool calls follow the session); a session whose directory no longer exists is dimmed with `(missing)` and refuses with a notice.
- `/cd <directory>` works at any time, mid-session too: the session moves, and the client's location follows it once the server reports the new directory. The model can run one command elsewhere with the `shell` tool's optional `cwd`; a `cwd` outside the project root asks even where `shell` is allowed.
- A prompt rejected with "no model selected" opens the `/models` picker with the prompt kept, and sends it after the pick; with no connected provider it names `/connect chatgpt` and `/connect <cell> <key>`. The daemon remembers the latest model and effort choices for new sessions.
- `/goal <text>` sets an active goal under the session metadata `goal`; `/goal pause` and `/goal resume` change its status; `/goal clear` removes it; `/goal` or `/goal status` opens details with the goal text, continuations used and, when paused, why. The far-right status badge reads `goal active` (also when paused) or `goal achieved`; clicking it in fullscreen opens the same details. Inline mode uses the keyboard command and never captures the mouse. A child session refuses `/goal`.
- The kernel runs the goal, so any client gets the same loop. When a goal becomes active it admits a synthetic message that carries the goal text and its acceptance criteria and asks the model to end its reply with a line containing only `GOAL COMPLETE` once the goal is achieved and verified. When a turn ends normally with an active goal and no such line, the kernel admits one more synthetic continuation, shown as `Goal: continuing (n)`. A line `GOAL COMPLETE` sets the status to `completed`. The goal pauses, with the reason kept on the goal, after two continuations that called no tools, or when a turn is interrupted, fails or is denied; `/goal resume` starts it again. A prompt you queue runs before the next continuation.
- `/undo` cancels the newest prompt while it is still queued; otherwise it interrupts a running turn, waits for idle and stages a revert at that prompt. The prompt text returns to the draft. `/redo` drops the staged revert; the next prompt commits it.
- `/connect <integration> <key>` never records the line in the prompt history. `/connect <integration>` or enter in the `/connect` list starts the integration's OAuth method, or else its login command, and waits for it. An OAuth start opens the URL in the browser; in `code` mode it also takes `/connect <integration> <code>`. The `chatgpt` cell logs in this way: the browser returns to the loopback callback, or you paste the redirect URL. Every cell with an `[auth]` key (`anthropic`, `openai`, `opencode-go`, `openrouter`, …) takes `/connect <cell> <key>`, stored in `credentials/<cell>`. `/connect custom <name> <base-url> [key]` installs an OpenAI-compatible cell at `cells/<name>/cell.toml` without a restart. When a cell names no models, `/models` lists the chat models its provider's documented list API returns (Anthropic, OpenAI, Gemini, OpenRouter, Groq, DeepSeek, Mistral, xAI, OpenCode Go, Ollama, LM Studio, the ChatGPT backend, or `GET <base_url>/models` for any other server), with the context and output limits the provider reports.
- `/inspect` shows context; `/diff` shows changed files. `/effort` opens the selected model's effort picker. `/effort <level>` changes effort in this session and remembers it for new sessions. `/models` refreshes the provider catalog and opens model selection without changing other open sessions. `/models varco/gpt-6.2-sol` selects a fully qualified model directly, even when it is absent from the cached catalog.
- `/export` writes `plasma-<session>.md` or `.json` to the temporary directory and names the path in a notice.
- `/cd <directory>` moves the open session (`POST /api/session/{id}/move`), which the server resolves against the session's directory and applies at the next step boundary. Before a session exists it switches the location the next session starts in; a relative directory is resolved against the current one. A leading `~` and `$NAME` or `${NAME}` expand from the client's environment, as in a shell (`/cd ~/repos/plasma`, `/cd $HOME/work`); an unset name is an error.

## Commands of the old TUI this client does not have

The TypeScript TUI removed in `5dca86a99f` had these commands. Each is left out on purpose:

| Command | Why it is not here |
|---|---|
| `/timeline` | Jumping to a message needs a scroll anchor for a block in the fullscreen view; inline mode leaves scrollback to the terminal. Client work, not server work. |
| `/worktrees` | Managing workspaces (`/api/worktree`) is planned with explicit workspace placement, which the server reserves but does not implement. |
| `/open`, `/projects`, `/project` | Opening another project (`/api/project`) restarts the location; the CLI's `plasma <dir>` does this. |
| `/plugins` | Plugin management (`/api/plugin`) belongs to the CLI. |
| `/codex` | Harness sessions (`/api/harness`) need a harness transcript surface this client does not draw. |
| `/watch`, `/channel`, `/conversations` | Watches, channels and the mailbox (`/api/watch`, `/api/session/{id}/channel`, `/api/session/{id}/mailbox`) need their own panels; out of scope for v1. |
| `/share`, `/editor` | Sharing is a removed hosted service; an external editor needs a suspend-and-resume terminal path. |
| `/copy` | The client can write the clipboard with OSC 52, but nothing selects the message to copy: that needs a message cursor in the fullscreen view. In inline mode the terminal's own selection copies scrollback. |
| `/restart` | The CLI supervises the server process; this client talks only to the endpoint in its handshake and follows a restarted server through the registration file. |
| `/debug` | `/api/debug/location` is a diagnostic dump; `/mcp` shows MCP state; `plasma doctor` and `plasma debug` show server diagnostics. |
| `/terminal` | `/api/experimental/session/{id}/terminal` is an experimental persistent PTY that needs an embedded terminal pane; `!` runs one shell command in the session. |

## Ids this client does not bind

**Tombstoned ids.** These ids are `reserved: true` in the manifest. They exist only so that older keybinds still parse, and they have no command in any client: `session.tab.history.forward`, `session.child.next`, `session.child.previous`, `dialog.plugins.install`, `session.sidebar.toggle`, `which-key.toggle`, `which-key.layout.toggle`, `which-key.pending.toggle`, `which-key.group.previous`, `which-key.group.next`, `which-key.scroll.up`, `which-key.scroll.down`, `which-key.page.up`, `which-key.page.down`, `which-key.home`, `which-key.end`.

**Ids the Rust v1 client ignores.** All other manifest ids, for example `app.exit`, `plasma.settings`, `session.new`, `session.tab.*`, `session.quick_switch.*`, `terminal.toggle`, `mcp.list`, `diff.*`, `input.*`, `prompt.*` and `dialog.*`, parse and have no effect. Some of their features are slash commands here (`/exit`, `/settings`, `/new`, `/mcp`) without a rebindable key; tabs, the terminal pane, the diff viewer, the stash, the timeline and search are not in v1. The full list is in the manifest.
