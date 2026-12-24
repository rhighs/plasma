# Cheatsheet

Complete reference for keys and slash commands in the TUI. Rebindable defaults and keybind IDs live in `crates/plasma-tui/src/keys.rs` (`KeyMap::default` and `BINDINGS`) and are verified by `cargo test -p plasma-tui --test keys`.

## Syntax and overrides

- Modifiers join with `+`. Sequences separate keys with a space: `ctrl+x t` means press and release `ctrl+x`, then press `t`.
- Override bindings under `[tui.keybinds]` in `~/.plasma/config.toml` (read-only for the client; see [settings](settings.md#tui)):

  ```toml
  [tui.keybinds]
  "session.list" = "ctrl+o"
  "session.toggle.thinking" = "<leader>r"
  "model.list" = "none"
  ```

  Values accept a single chord, a comma-separated fallback list (first valid chord wins), `"none"`, or `false` to unbind. Unrecognized keybind IDs are ignored, and unparsable chords leave the action unbound. Unsupported modifiers (`alt`, `meta`) in any alternative produce a config error rather than binding a bare key.
- Current binding constraints:
  - Only `session.toggle.thinking` accepts `<leader>` sequences (`leader` defaults to `ctrl+x`).
  - `session.interrupt`, `session.page.up`, and `session.page.down` accept plain keys or `ctrl+` chords.
  - All other rebindable global actions require a single `ctrl+` chord.

## Rebindable keys

| Default | Action | Keybind id |
| --- | --- | --- |
| `ctrl+x t` | Show or hide reasoning for the active session | `session.toggle.thinking` |
| `esc` | Interrupt the running turn (see [Global keys](#global-keys)) | `session.interrupt` |
| `ctrl+s` | Open sessions overlay | `session.list` |
| `ctrl+t` | Open models overlay | `model.list` |
| `ctrl+p` | Open command palette | `command.palette.show` |
| `ctrl+a` | Open tasks overlay for subagents and background shells (`/tasks`) | `agents.focus` |
| `ctrl+g` | Open help overlay | `help.show` |
| `ctrl+r` | Retry the latest rejected prompt or skip retry backoff | `session.retry` |
| `ctrl+o` | Toggle expansion of all tool calls (in place in fullscreen; uncommitted calls in `--inline`) | `transcript.expand` |
| `pageup` | Scroll fullscreen transcript up one page (or open inline history view) | `session.page.up` |
| `pagedown` | Scroll fullscreen transcript down one page | `session.page.down` |
| `ctrl+x` | Prefix key for `<leader>` sequences | `leader` |

Most terminals encode `ctrl+m`, `ctrl+enter`, and `shift+enter` identically to `enter` unless Kitty keyboard reporting (`terminal.kitty_keyboard`) is active. Use `alt+enter` or `ctrl+j` to insert newlines reliably anywhere.

## Global keys

Fixed keys active whenever no popup, form, or overlay has focus:

| Key | Action |
| --- | --- |
| `enter` | Submit draft. On an empty draft, open the newest active (`running` or `waiting`) child session. |
| `alt+enter`, `ctrl+j` | Insert a newline (`shift+enter` also works when the terminal distinguishes it). |
| `ctrl+c` | Clear the draft without interrupting active work or quitting. |
| `ctrl+u` | Clear the draft. |
| `ctrl+a` | Select all draft text when non-empty; open tasks overlay when empty. |
| `ctrl+l` | Redraw the screen without duplicating native scrollback. |
| `esc` | Close popups/overlays first. Inside a child session (running or idle), step back to the parent without interrupting it (use `↓` → `x` or `/tasks` → `x` to stop a running child). In a top-level session, interrupt a running turn (with a 400 ms cooldown) or exit shell mode on an empty draft. |
| `!` (empty draft) | Toggle shell mode. Submit normally, or prefix with `& command` to launch a background shell task immediately. While a turn runs, the command waits as a `queued next turn` row until its shell row starts. |
| `?` (empty draft), `f1` | Open help overlay. |
| `↑` `↓` `←` `→` `home` `end` | Move cursor (`↑` on line 1 and `↓` on the last line cycle prompt history). |
| `shift+` arrows, `shift+home`, `shift+end` | Extend text selection. |
| `alt+↑` / `alt+↓` | Step through previous / next submitted prompts. |
| `backspace`, `delete` | Delete backward / forward. |
| `tab` | Insert a tab character. |

Bracketed pastes strip control bytes so pasted text cannot accidentally submit or approve anything. Pastes over 800 characters or 10 lines collapse into a single pill (`[Pasted text #1 +42 lines]` or `+1200 chars`) that edits atomically while sending the full text on submit and history recall.

## Tasks panel and background shell viewer

When subagents or background shell commands run, an anchored panel lists active items (subagents show tree rows; background shells show a pulsing spinner, `$` prefix, and `bg` badge). Press `↓` from the last line of the composer to focus rows, `↑`/`↓` to move, `enter` to open (subagent session or live `ShellView` output stream), and `esc` or typing to leave the panel.

With a panel row selected:

| Key | Action |
| --- | --- |
| `x` | Prompt to stop the selected subagent or background shell. |
| `X` | Prompt to stop all running and queued subagents and background shells of this session. |
| `y` | Confirm stop (any other key cancels). |

Task states display as `queued` (waiting on `[agents] max_concurrent` or session queue), `blocked`, `needs you` (waiting for input in its session), or `stopped`. Finished tasks clear from the panel.

Inside the background shell stream viewer (`ShellView`, opened by selecting a background shell row and pressing `enter`, or from `/tasks`):

| Key | Action |
| --- | --- |
| `↑` `↓`, `pgup` `pgdn` | Scroll through the live log tail (up to 512 KiB); `home` jumps to the top and `end` resumes auto-follow. |
| `x`, `ctrl+c` | Prompt to stop (`y` confirms) if running; `ctrl+c` closes the viewer once finished. |
| `esc` | Return to the session transcript. |

## Home

`/home` opens the home screen from any session while keeping composer focus (starting `plasma` opens straight into a fresh conversation). On an empty draft:

| Key | Action |
| --- | --- |
| `tab`, `↓` | Move selection forward across Now and Recent panels. |
| `shift+tab`, `↑` | Move selection backward. |
| `enter` | Open the highlighted session or task. |
| `esc` | Return to the active conversation. |
| any character | Type into the composer and leave Home. |

See [Home](tui-interfaces.md#home).

## Prompt delivery

Submitted prompts steer active turns by default (`steer`), entering at the next step boundary. Pending prompts stack above the composer (up to two previews plus an overflow count). Narrow/short screens fold the stack while keeping the activity strip, composer, status bar, and at least one transcript line visible.

Status badges:

- `Submitting`: awaiting kernel acknowledgment.
- `Checking delivery`: requires reconciliation rather than automatic resend.
- `Steer next step`, `Queued next turn`, `Preparing`: accepted and waiting to enter a model step. Once consumed, prompts leave the pending stack and appear once in the transcript labeled `You`.

Send a follow-up prompt to correct or clarify work that has already started.

## Mouse

Fullscreen captures the mouse:

- The wheel scrolls the transcript, or the open overlay, popup, agents panel, or shell viewer.
- Dragging across transcript or draft text selects it and copies it through OSC 52 on release.
- Holding `Shift` or `Option` (depending on the terminal) while dragging gives native selection.

`--inline` leaves scrolling, selection, and copying to your terminal. The exceptions are the history view (`pgup`) and the shell viewer, where Plasma captures the mouse so the wheel scrolls them.

See [Screen modes](tui-interfaces.md#screen-modes).

## Popups

Typing `/` opens fuzzy slash-command and skill completion (subsequence matching such as `/mdl` -> `/models`, plus typo tolerance ranked afterward). Typing `/<command>` followed by a space completes arguments from local state (capped at 50 items) for `/models`, `/effort`, `/resume`, `/skills`, `/review`, `/goal`, and `/mcp`. Typing `@` opens agent and workspace-file completion, attaching picked files while leaving `@path` in text.

| Key | Action |
| --- | --- |
| `tab` | Accept the highlighted item without submitting. |
| `enter` | Complete and run a leading slash command; accept an `@` mention without submitting. |
| `esc` | Dismiss popup without interrupting. |
| `ctrl+c` | Clear draft and dismiss popup. |
| `↑` / `↓` | Move selection. |
| typing, cursor keys, `backspace`, `delete` | Edit draft and refine filtering live. |

## Questions and forms in the composer box

Pending agent questions and forms temporarily occupy the composer box while preserving your draft. For 500 ms after a form appears (and while you keep typing), answer keys and `enter` stay locked out so typeahead never submits accidentally; pause briefly, then answer (`esc` and `ctrl+c` still cancel immediately).

| Key | Action |
| --- | --- |
| `1`-`9` | Select a numbered choice (auto-submits single questions; digits type normally in custom text). |
| `0`, `esc`, `ctrl+c` | Cancel (`0` cancels when no custom text is typed). |
| `↑` / `↓` | Switch fields or move options. |
| `enter` | Submit (focused unpicked choice submits the highlighted option). |
| `tab` / `shift+tab` | Next / previous field. |
| `←` / `→` | Cycle options of a choice. |
| `space` | Toggle checkbox, select choice, toggle multiselect option, or type space in text. |

Subagent questions surface here tagged with the child session so you can answer directly from the parent view.

## Overlays

Applies to sessions, models, tasks, questions, commands, skills, MCP servers, integrations, settings, and help:

| Key | Action |
| --- | --- |
| `enter` | Select or open row. |
| `esc` | Close overlay. |
| `↑` / `↓`, `pgup` / `pgdn` | Move selection. |
| typing, `backspace` | Filter rows (in filterable list overlays). |
| `x` (`/tasks`, empty filter) | Prompt to stop (`y` confirms) the selected running subagent or background shell. |
| `r` (`/tasks`, `/resume`, empty filter) | In `/tasks`: restart a finished subagent task in its child session. In `/resume`: switch and resume/retry immediately. |

## Slash commands

Drafts starting with a recognized `/name` run as commands; unrecognized `/paths` submit as normal prompt text. Press `/help`, `f1`, `ctrl+g`, or `?` (on an empty draft) for live commands and keys.

The tables below generate directly from `crates/plasma-tui-core/src/commands.rs`. Regenerate with `PLASMA_UPDATE_CHEATSHEET=1 cargo test -p plasma-tui-core --test commands` whenever commands change; the test fails if they drift.

<!-- commands:start (generated from crates/plasma-tui-core/src/commands.rs) -->

### App

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/help` | `ctrl+g` | client | Commands and keys. |
| `/exit` | - | client | Quit plasma. |
| `/settings` | - | client | Preferences, theme, skills, compaction and resources. |

### Session

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/new` | - | client | Start a new session. |
| `/home` | - | client | Recent and active sessions. |
| `/resume` | `ctrl+s` | client | Browse and switch sessions. |
| `/cd <directory>` | - | client | Change working directory. |
| `/tasks` | `ctrl+a` | client | Inspect running tasks and subagents. |
| `/questions` | - | client | Pending agent questions. |

### Conversation

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/goal [text\|status\|clear\|pause\|resume]` | - | client | Manage the session goal. |
| `/diff` | - | client | Show changed files. |
| `/compact` | - | client | Compact conversation history. |
| `/review [commit\|branch\|pr]` | - | kernel | Review code changes. |
| `/init` | - | kernel | Guided AGENTS.md setup. |

### Model

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/models [provider/model]` | `ctrl+t` | client | Switch model. |
| `/effort [level]` | - | client | Set reasoning effort. |

### Tools and integrations

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/skills` | - | client | Browse skills. |
| `/mcp [add\|remove\|login\|logout <name>]` | - | client | Manage MCP servers. |
| `/connect [provider [key]]` | - | client | Connect a model provider. |

<!-- commands:end -->

### Command notes

- `/new`: Detaches from the current conversation (keeping it saved); the next prompt opens a fresh session using the active agent and shared model default.
- `/settings`: Saves preferences under `preferences.settings` in `state.toml` (`$XDG_STATE_HOME/plasma/state.toml`) without altering `config.toml` (except `compact at`, `[skills]`, and host `[resources]`, which update global config live; sandbox resource changes apply to the active session only). CLI `--inline` still wins for that launch.
- `/resume`: Shows sessions across all directories newest first; press `tab` to filter to the current directory. Picking a session in another directory moves the client there (missing directories appear dimmed as `(missing)` and cannot be opened).
- `/cd <directory>`: Moves the active session (or next session's launch directory) at the next step boundary, expanding `~`, `$NAME`, and `${NAME}` (unset variables error).
- `/models` and `/effort`: `/models` refreshes provider catalogs and switches only the active session (fully qualified IDs like `/models provider/model` work even if uncached). A prompt rejected for lacking a model opens `/models` while keeping your draft. `/effort <level>` updates the current session and becomes the default for new sessions.
- `/goal`: `/goal <text>` activates a kernel-driven goal loop (`metadata.goal`) that instructs the model to end with a standalone `GOAL COMPLETE` line once done and verified. Normal turns without `GOAL COMPLETE` automatically continue (`Goal: continuing (n)`), pausing after two no-tool continuations or on error/interrupt. Manage with `/goal`, `/goal status`, `/goal pause`, `/goal resume`, or `/goal clear`. Unavailable inside child sessions.
- `/connect`: `/connect <provider> <key>` skips prompt history and stores credentials in `credentials/<provider>`. `/connect <provider>` opens a form for the API key. `/connect custom <name> <base-url> [key]` adds an OpenAI-, Anthropic-, or Gemini-compatible `[providers.<name>]` entry to `~/.plasma/config.toml` immediately. Providers without explicit model entries query their documented `/models` API dynamically.
