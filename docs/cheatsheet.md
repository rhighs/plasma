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
| `esc` | Interrupt a running turn by default. When idle, leave shell mode if the draft is empty, otherwise return to the parent session. Popups and overlays close first. |
| `!` (empty draft) | Toggle shell mode. A submitted draft then runs as a shell command. |
| `?` (empty draft), `f1` | Help sheet. |
| `↑` `↓` `←` `→` `home` `end` | Move the cursor. `↑` on the first line and `↓` on the last line step through submitted prompts instead. |
| `shift+` arrows, `shift+home`, `shift+end` | Extend the selection. |
| `alt+↑` / `alt+↓` | Previous / next submitted prompt. |
| `backspace`, `delete` | Delete backward / forward. |
| `tab` | Insert a tab. |

A bracketed paste is inserted as text. Its control bytes are removed, so a paste cannot submit, approve or launch anything. A paste over 800 characters or 10 lines shows as one placeholder, `[Pasted text #1 +42 lines]` (or `+1200 chars` for one long line): backspace and delete remove it whole, the cursor steps over it, and the prompt sends the full text. History keeps the placeholder, and a recalled prompt sends the full text again.

## Prompt delivery

The composer border names the delivery mode. `/delivery queue` queues future prompts for a later turn; `/delivery steer` restores the default, which steers the next model step while work is running. Changing the mode does not change prompts already accepted by the server. Both commands are available through the command palette.

Pending prompts appear above the input: up to two previews, then a count of additional prompts. `/pending` opens their full text and attachment details. Compact terminals collapse the stack while retaining the working indicator, input, status and a transcript row. Submitting and preparing prompts have a small animated marker; `NO_COLOR` keeps it static. Prompt text itself never animates.

`Submitting` means no acknowledgment yet; `Checking delivery` means the outcome needs reconciliation, not a safe automatic resend. `Steer next step`, `Queued next turn` and `Preparing` mean accepted but not yet included in a model step. `You · included in step` appears only with a consuming-step receipt, not merely acceptance; it does not prove the remote provider received the request. Included prompts leave the stack rather than gaining a duplicate transcript entry. Older history without receipts is labeled only `You`.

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

`/` at the start of a word opens the slash-command popup, also in the middle of a draft; a recognized command is drawn in its own colour, but only a draft that starts with it runs. `@` at the start of a word opens the mention popup: agents, configured references and files in the location. A picked file is attached to the prompt while its `@path` stays in the text.

| Key | Action |
|---|---|
| `tab` | Accept the selected item. |
| `enter` | In the slash popup, submit the draft as typed; in the mention popup, accept the selected item. |
| `esc` | Dismiss without interrupting. |
| `ctrl+c` | Clear the draft and dismiss. |
| `↑` / `↓` | Previous / next item. |
| `←` `→` `home` `end` `backspace` `delete`, typing | Edit the draft. The popup filters as you type. |

## Requests in the composer box

A pending permission or form takes the composer box's place until it is answered; the draft is kept.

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

The `/inspect` overlay uses `left` / `right` or `tab` / `shift+tab` to cycle tabs, `up` / `down` to scroll servers, and `esc` to close.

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

Only a draft that starts with a known `/name` runs a command; `clear` typed as a word is a prompt. `/` at the start of a word opens fuzzy completion over every name and alias below plus the server's own commands, and `/help` (or `f1`, `ctrl+g`, `?` on an empty draft) opens the same list grouped, with the live chord of each command. A command that switches a mode shows its current state in its completion row (`/fast on`, `/ultracode off`, `/effort high`, `/models provider/model`, `/theme auto`, `/goal` with its text), read from the same session state as the footer. An unknown `/name` submits as a prompt, so absolute paths work too. Server commands that are not listed here (MCP prompts, commands from `command(s)/` directories and plugin commands, as `GET /api/command` lists them) run on the server.

The tables below are generated from the command manifest in `crates/plasma-tui-core/src/commands.rs`. Regenerate them with `PLASMA_UPDATE_CHEATSHEET=1 cargo test -p plasma-tui-core --test commands`; the same test fails when they drift.

<!-- commands:start (generated from crates/plasma-tui-core/src/commands.rs) -->

### App

| Command | Aliases | Key | Source | What it does |
|---|---|---|---|---|
| `/help` |  | `ctrl+g` | client | Show every command and key. |
| `/exit` | `/quit`, `/q` |  | client | Quit the client. |
| `/settings` |  |  | client | Client settings, saved to state.toml. |
| `/theme [auto\|truecolor\|256\|16\|mono]` | `/themes` |  | client | Pick the colour tier. |
| `/mode [fullscreen\|inline]` |  |  | client | Switch between the fullscreen and the inline screen. |
| `/fullscreen` |  |  | client | Draw on the alternate screen with a scrollable transcript. |
| `/inline` |  |  | client | Draw an inline viewport under the terminal's scrollback. |

### Session

| Command | Aliases | Key | Source | What it does |
|---|---|---|---|---|
| `/search` |  |  | client | Search retained history in a read-only view. |
| `/new` |  |  | client | Start a new session with the next prompt, keeping the model and agent. |
| `/clear` | `/reset` |  | client | Like /new, and clear the screen. |
| `/sessions` | `/resume`, `/continue` | `ctrl+s` | client | Switch to a session in any directory; tab limits the list to this one. |
| `/rename [title]` |  |  | client | Rename the session; without a title the server writes one. |
| `/fork` |  |  | client | Copy the session into a new one and switch to it. |
| `/export [md\|json]` |  |  | client | Write the transcript to a file in the temporary directory. |
| `/cd <directory>` |  |  | client | Move the session to another directory; before a session, switch the location. |
| `/save-agent <id>` |  |  | client | Save the session's agent to the project under the given id. |
| `/save-agent-global <id>` |  |  | client | Save the session's agent to the global configuration under the given id. |
| `/tasks` | `/subagents` | `ctrl+a` | client | Open a child session: a task, subagent or teammate. |

### Conversation

| Command | Aliases | Key | Source | What it does |
|---|---|---|---|---|
| `/delivery [steer\|queue]` |  |  | client | Choose delivery for future prompts. |
| `/pending` |  |  | client | Show pending prompt details. |
| `/latest` |  |  | client | Jump to latest output (End). |
| `/goal [text\|status\|clear\|pause\|resume]` |  |  | client | Show, set, clear, pause or resume the session goal. |
| `/btw <question>` |  |  | client | Ask a side question; the answer is not added to the session. |
| `/undo` | `/revert` |  | client | Take back the last prompt and put its text in the draft. |
| `/redo` |  |  | client | Drop the staged undo and restore the history. |
| `/context` |  |  | client | Show what the next request carries, by category. |
| `/diff` |  |  | client | List the files the session changed. |
| `/compact` |  |  | client | Summarise the history to free context. |
| `/retry` |  |  | client | Retry a step that is waiting out its backoff now. |
| `/review [commit\|branch\|pr]` |  |  | server | Review changes; defaults to uncommitted changes. |
| `/init` |  |  | server | Guided AGENTS.md setup. |

### Model and agent

| Command | Aliases | Key | Source | What it does |
|---|---|---|---|---|
| `/models [provider/model]` | `/model` | `ctrl+t` | client | Switch the session's model. |
| `/effort [level]` |  |  | client | Pick the reasoning effort for the session's model. |
| `/fast [on\|off]` |  |  | client | Use the GPT priority tier for the session: faster, costs more; toggles without an argument. |
| `/agents [name]` | `/agent` |  | client | Switch the session's primary agent. |

### Tools and integrations

| Command | Aliases | Key | Source | What it does |
|---|---|---|---|---|
| `/skills` |  |  | client | Browse skills; enter starts its /name in the draft. |
| `/update-capsules` |  |  | client | Fetch every skill capsule from its source again. |
| `/inspect` |  |  | client | Inspect session usage, context and integrations. |
| `/mcp [add\|import\|remove\|login\|logout <name>]` | `/mcps` |  | client | MCP servers: enter connects or disconnects, a adds, e edits, d deletes, i imports, l logs in, x logs out. |
| `/stem [new]` | `/stems` |  | client | Stems: scheduled agents; enter opens the latest run, n germinates, r runs, p pauses, m sets the model, d deletes. |
| `/aclp [add\|remove <name>\|enable\|disable\|test <name>\|recent]` |  |  | client | ACLP servers: a adds, d deletes, t tests, e toggles, enter shows what one did this session. |
| `/connect [provider [key\|code]]` | `/login` |  | client | Log in to a provider: ChatGPT, an API key or a custom OpenAI-compatible URL. |
| `/status` |  |  | client | Show the server version and the MCP servers' state. |

### Workflows

| Command | Aliases | Key | Source | What it does |
|---|---|---|---|---|
| `/workflows` |  | `ctrl+w` | client | Workflow runs across sessions and launchable definitions. |
| `/approvals` |  |  | client | Saved workflow launch approvals. |
| `/ultracode [on\|off]` |  |  | client | Plan every substantive task of the session as a dynamic workflow; toggles without an argument. |

<!-- commands:end -->

Notes:

- `/new` and `/clear` leave the session; the next prompt creates a new one with the agent and model of the session you left. `/clear` (or `/reset`) also clears the screen and its scrollback. Server data is never deleted.
- `/settings` and `/theme` write the `settings` object under `preferences` in `state.toml` (`$XDG_STATE_HOME/plasma/state.toml`); `config.toml` stays read-only. A `--screen` flag still wins over the stored screen.
- `/sessions` lists every session of every directory, newest first, with its directory (`~` for home, cut in the middle when long); `tab` limits the list to the current directory and back, and the filter matches directory text too. Picking a session from another directory moves the client to that directory (the footer, file mentions and tool calls follow the session); a session whose directory no longer exists is dimmed with `(missing)` and refuses with a notice.
- `/cd <directory>` works at any time, mid-session too: the session moves, and the client's location follows it once the server reports the new directory. The model can run one command elsewhere with the `shell` tool's optional `cwd`; a `cwd` outside the project root asks even where `shell` is allowed.
- A prompt rejected with "no model selected" opens the `/models` picker with the prompt kept, and sends it after the pick; with no connected provider it names `/connect chatgpt` and `/login <cell> <key>`. The pick is remembered in `state.toml` and new sessions start on it.
- `/goal <text>` sets an active goal under the session metadata `goal`; `/goal pause` and `/goal resume` change its status; `/goal clear` removes it; `/goal` or `/goal status` opens details with the goal text, continuations used and, when paused, why. The far-right status badge reads `goal active` (also when paused) or `goal achieved`; clicking it in fullscreen opens the same details. Inline mode uses the keyboard command and never captures the mouse. A child session refuses `/goal`.
- The kernel runs the goal, so any client gets the same loop. When a goal becomes active it admits a synthetic message that carries the goal text and its acceptance criteria and asks the model to end its reply with a line containing only `GOAL COMPLETE` once the goal is achieved and verified. When a turn ends normally with an active goal and no such line, the kernel admits one more synthetic continuation, shown as `Goal: continuing (n)`. A line `GOAL COMPLETE` sets the status to `completed`. The goal pauses, with the reason kept on the goal, after two continuations that called no tools, or when a turn is interrupted, fails or is denied; `/goal resume` starts it again. A prompt you queue runs before the next continuation.
- `/undo` cancels the newest prompt while it is still queued; otherwise it interrupts a running turn, waits for idle and stages a revert at that prompt. The prompt text returns to the draft. `/redo` drops the staged revert; the next prompt commits it.
- `/login` is `/connect`. `/connect <integration> <key>` never records the line in the prompt history. `/connect <integration>` or enter in the `/connect` list starts the integration's OAuth method, or else its login command, and waits for it. An OAuth start opens the URL in the browser; in `code` mode it also takes `/login <integration> <code>`. The `chatgpt` cell logs in this way: the browser returns to the loopback callback, or you paste the redirect URL. Every cell with an `[auth]` key (`anthropic`, `openai`, `opencode-go`, `openrouter`, …) takes `/login <cell> <key>`, stored in `credentials/<cell>`. `/login custom <name> <base-url> [key]` installs an OpenAI-compatible cell at `cells/<name>/cell.toml` without a restart. When a cell names no models, `/models` lists the chat models its provider's documented list API returns (Anthropic, OpenAI, Gemini, OpenRouter, Groq, DeepSeek, Mistral, xAI, OpenCode Go, Ollama, LM Studio, the ChatGPT backend, or `GET <base_url>/models` for any other server), with the context and output limits the provider reports.
- `/context`, `/diff` and `/status` print their report as a notice. `/effort` opens a picker of the session model's own levels with its default marked; `/effort <level>` sets one and `/effort default` clears it. Before a session exists, `/effort` and a `/models` pick apply to the next session.
- `/export` writes `plasma-<session>.md` or `.json` to the temporary directory and names the path in a notice.
- `/cd <directory>` moves the open session (`POST /api/session/{id}/move`), which the server resolves against the session's directory and applies at the next step boundary. Before a session exists it switches the location the next session starts in; a relative directory is resolved against the current one. A leading `~` and `$NAME` or `${NAME}` expand from the client's environment, as in a shell (`/cd ~/repos/plasma`, `/cd $HOME/work`); an unset name is an error.
- `/save-agent <id>` and `/save-agent-global <id>` save the session's agent (`POST /api/agent`) to the project or the global configuration.
- `/ultracode` toggles the session metadata `ultracode`; `/ultracode on` and `/ultracode off` set it. See [Ultracode](workflows.md#ultracode).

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
| `/search` | Searching the session needs a match index over the cached rows and a highlight pass in the fullscreen view; in inline mode the terminal's own search covers the scrollback. Client work, not server work. |
| `/copy` | The client can write the clipboard with OSC 52, but nothing selects the message to copy: that needs a message cursor in the fullscreen view. In inline mode the terminal's own selection copies scrollback. |
| `/restart` | The CLI supervises the server process; this client talks only to the endpoint in its handshake and follows a restarted server through the registration file. |
| `/debug` | `/api/debug/location` is a diagnostic dump; `/status` reports the server and MCP state, and `plasma debug` prints the rest. |
| `/terminal` | `/api/experimental/session/{id}/terminal` is an experimental persistent PTY that needs an embedded terminal pane; `!` runs one shell command in the session. |

## Ids this client does not bind

**Tombstoned ids.** These ids are `reserved: true` in the manifest. They exist only so that older keybinds still parse, and they have no command in any client: `session.tab.history.forward`, `session.child.next`, `session.child.previous`, `dialog.plugins.install`, `session.sidebar.toggle`, `which-key.toggle`, `which-key.layout.toggle`, `which-key.pending.toggle`, `which-key.group.previous`, `which-key.group.next`, `which-key.scroll.up`, `which-key.scroll.down`, `which-key.page.up`, `which-key.page.down`, `which-key.home`, `which-key.end`.

**Ids the Rust v1 client ignores.** All other manifest ids, for example `app.exit`, `plasma.settings`, `session.new`, `session.tab.*`, `session.quick_switch.*`, `terminal.toggle`, `mcp.list`, `diff.*`, `input.*`, `prompt.*` and `dialog.*`, parse and have no effect. Some of their features are slash commands here (`/exit`, `/settings`, `/new`, `/mcp`) without a rebindable key; tabs, the terminal pane, the diff viewer, the stash, the timeline and search are not in v1. The full list is in the manifest.
