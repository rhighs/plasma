# Cheatsheet

Complete reference for keys and slash commands in the Rust TUI. This document tracks two code sources directly:

- `crates/plasma-tui/src/keys.rs`: default chords (`KeyMap::default`), rebindable IDs (`BINDINGS`), and fixed per-surface keys.
- `crates/plasma-tui/keybind-manifest.json`: keybind manifest checked by `cargo test -p plasma-tui --test keys`.

Out of 250 historical IDs in the manifest, the Rust client binds 11 actions plus `leader` as a chord prefix; the rest parse cleanly and do nothing (see [Ids this client does not bind](#ids-this-client-does-not-bind)).

## Syntax and overrides

- Modifiers join with `+`. Sequences separate keys with a space: `ctrl+x t` means press and release `ctrl+x`, then press `t`.
- **Client default** is the active binding when `[tui.keybinds]` has no override. Manifest defaults reflect an older client and are shown only for reference.
- Override bindings under `[tui.keybinds]` in `~/.plasma/config.toml` (read-only for the client; see [settings](settings.md#tui)):

  ```toml
  [tui.keybinds]
  "session.list" = "ctrl+o"
  "session.toggle.thinking" = "<leader>r"
  "model.list" = "none"
  ```

  Values accept a single chord, a comma-separated fallback list (first valid chord wins), `"none"`, or `false` to unbind. Unparseable chords leave the action unbound. Unsupported modifiers (`alt`, `meta`) in any alternative produce a config error rather than binding a bare key.
- Current binding constraints:
  - Only `session.toggle.thinking` accepts `<leader>` sequences (`leader` defaults to `ctrl+x`).
  - `session.interrupt`, `session.page.up`, and `session.page.down` accept plain keys or `ctrl+` chords.
  - All other rebindable global actions require a single `ctrl+` chord.

## Rebindable keys

| Client default | Action | Keybind id | Manifest default |
| --- | --- | --- | --- |
| `ctrl+x t` | Show or hide reasoning for the active session | `session.toggle.thinking` | `<leader>shift+t` |
| `esc` | Interrupt the running turn (see [Global keys](#global-keys)) | `session.interrupt` | `esc` |
| `ctrl+s` | Open sessions overlay | `session.list` | `<leader>l` |
| `ctrl+t` | Open models overlay | `model.list` | `<leader>m` |
| `ctrl+p` | Open command palette | `command.palette.show` | `ctrl+p` |
| `ctrl+a` | Open tasks overlay for subagents and background shells (`/tasks`) | `agents.focus` | `<leader>o` |
| `ctrl+g` | Open help overlay | `help.show` | `f1` |
| `ctrl+r` | Retry the latest rejected prompt or skip retry backoff | `session.retry` | `<leader>shift+r` |
| `ctrl+o` | Toggle expansion of all tool calls (in place in fullscreen; uncommitted calls in `--inline`) | `transcript.expand` | `none` |
| `pageup` | Scroll fullscreen transcript up one page (or open inline history view) | `session.page.up` | `pageup,ctrl+alt+b` |
| `pagedown` | Scroll fullscreen transcript down one page | `session.page.down` | `pagedown,ctrl+alt+f` |
| `ctrl+x` | Prefix key for `<leader>` sequences | `leader` | `ctrl+x` |

Most terminals encode `ctrl+m`, `ctrl+enter`, and `shift+enter` identically to `enter` unless Kitty keyboard reporting (`terminal.kitty_keyboard`) is active. Use `alt+enter` or `ctrl+j` to insert newlines reliably anywhere.

## Global keys

Fixed keys active whenever no popup, permission request, form, or overlay has focus:

| Key | Action |
| --- | --- |
| `enter` | Submit draft. On an empty draft, open the newest child session. |
| `alt+enter`, `ctrl+j` | Insert a newline (`shift+enter` also works when the terminal distinguishes it). |
| `ctrl+c` | Clear the draft without interrupting active work or quitting. |
| `ctrl+u` | Clear the draft. |
| `ctrl+a` | Select all draft text when non-empty; open tasks overlay when empty. |
| `ctrl+l` | Redraw/re-emit the transcript at the current terminal width. |
| `esc` | Close popups/overlays first. Otherwise interrupt a running turn, exit shell mode on an empty draft, or step back to the parent session (inside a child session, `esc` returns to the parent without stopping the child; use `/interrupt` to stop it). |
| `!` (empty draft) | Toggle shell mode. Submit normally, or prefix with `& command` to launch a background shell task immediately. |
| `?` (empty draft), `f1` | Open help overlay. |
| `↑` `↓` `←` `→` `home` `end` | Move cursor (`↑` on line 1 and `↓` on the last line cycle prompt history). |
| `shift+` arrows, `shift+home`, `shift+end` | Extend text selection. |
| `alt+↑` / `alt+↓` | Step through previous / next submitted prompts. |
| `backspace`, `delete` | Delete backward / forward. |
| `tab` | Insert a tab character. |

Bracketed pastes strip control bytes so pasted text cannot accidentally submit or approve anything. Pastes over 800 characters or 10 lines collapse into a single pill (`[Pasted text #1 +42 lines]` or `+1200 chars`) that edits atomically while sending the full text on submit and history recall.

## Tasks panel and background shell viewer

When subagents or background shell commands run, an anchored panel lists active tasks (subagents show tree rows; background shells show a `$` prefix, animated `▁▃▅▇` activity bar, and `bg` badge). On an empty draft, press `↓` to focus rows, `↑`/`↓` to move, `enter` to open (subagent session or live `ShellView` output stream), and `esc` or typing to leave the panel.

With a panel row selected:

| Key | Action |
| --- | --- |
| `x` | Prompt to stop the selected subagent or background shell. |
| `X` | Prompt to stop all running and queued subagents of this session. |
| `y` | Confirm stop (any other key cancels). |

Task states display as `queued` (waiting on `[agents] max_concurrent` or session queue), `blocked`, `needs you` (waiting for input in its session), or `stopped`. Finished tasks clear from the panel; resumed sessions cannot be stopped from here.

Inside the background shell stream viewer (`ShellView`, opened by clicking a background shell row or pressing `enter` on it):

| Key / Input | Action |
| --- | --- |
| `↑` `↓`, `pgup` `pgdn`, mouse wheel | Scroll through the live log tail (up to 512 KiB); `end` resumes auto-follow. |
| `x` | Stop the running background command. |
| `esc`, click header | Return to the session transcript. |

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

Submitted prompts steer active turns by default (`steer`). Switch modes anytime with `/delivery queue` (queues future prompts for the next turn and marks the composer border) or `/delivery steer` (restores default steering at the next step boundary). Mode switches affect subsequent prompts only.

Pending prompts stack above the composer (up to two previews plus an overflow count; `/pending` shows full details). Narrow/short screens fold the stack while keeping the activity strip, composer, status bar, and at least one transcript line visible.

Status badges:

- `Submitting`: awaiting kernel acknowledgment.
- `Checking delivery`: requires reconciliation rather than automatic resend.
- `Steer next step`, `Queued next turn`, `Preparing`: accepted and waiting to enter a model step. Once consumed, prompts leave the pending stack and appear once in the transcript labeled `You`.

Send a follow-up prompt to correct or clarify work that has already started.

## Mouse

In `--inline` mode at the live prompt, your terminal emulator owns scrolling, search, and raw text selection. Press `pgup` to open the retained history viewer with in-app wheel scrolling, and `esc` to return to native terminal mouse handling. Fullscreen mode selects transcript or composer content cleanly without chrome borders.

| Input | Action |
| --- | --- |
| click a tool call | Expand or collapse full command, output, or diff in place. |
| click `+N more` | Expand or fold a grouped tool run. |
| click a background shell row | Open the live `ShellView` stream viewer for that command. |
| click a finished subagent | Expand or collapse its full result. |
| mouse wheel | Scroll the transcript or `ShellView`. |
| drag | Select and auto-copy content only (confined to transcript or composer text; gutters, borders, status bar, and popups are excluded; wrapped draft lines copy back unwrapped). |

## Popups

Typing `/` opens fuzzy slash-command and skill completion (subsequence matching such as `/mdl` -> `/models`, plus typo tolerance ranked afterward). Typing `/<command>` followed by a space completes arguments from local state (capped at 50 items) for `/models`, `/effort`, `/sessions`, `/skills`, `/theme`, `/delivery`, `/mode`, `/export`, `/quiet`, `/review`, `/goal`, and `/mcp`. Typing `@` opens agent and workspace-file completion, attaching picked files while leaving `@path` in text.

| Key | Action |
| --- | --- |
| `tab` | Accept the highlighted item without submitting. |
| `enter` | Complete and run a leading slash command; accept an `@` mention without submitting. |
| `esc` | Dismiss popup without interrupting. |
| `ctrl+c` | Clear draft and dismiss popup. |
| `↑` / `↓` | Move selection. |
| typing, cursor keys, `backspace`, `delete` | Edit draft and refine filtering live. |

## Requests in the composer box

Pending permission prompts and forms temporarily occupy the composer box while preserving your draft. For 500 ms after a request appears (and while you keep typing), answer keys and `enter` stay locked out so typeahead never approves or submits accidentally; pause briefly, then answer (`esc` and `ctrl+c` still cancel immediately).

| Key | Permission request | Form |
| --- | --- | --- |
| `1`, `a` | Allow once | `1`-`9` select a numbered choice (auto-submits single questions; digits type normally in custom text) |
| `2`, `s` | Allow always | - |
| `3`, `d`, `esc`, `ctrl+c` | Reject | `0` (when no custom text is typed), `esc`, `ctrl+c` cancel |
| `↑` `↓` `pgup` `pgdn` | Scroll long request | `↑` / `↓` switch fields |
| `enter` | - | Submit (focused unpicked choice submits the highlighted option) |
| `tab` / `shift+tab` | - | Next / previous field |
| `←` / `→` | - | Cycle options of a choice |
| `space` | - | Toggle checkbox, select choice, toggle multiselect option, or type space in text |

Subagent permission and form requests surface here tagged with the child session so you can answer directly from the parent view.

## Overlays

Applies to sessions, models, agents, tasks, commands, skills, MCP servers, integrations, themes, settings, `/btw`, and help:

| Key | Action |
| --- | --- |
| `enter` | Select or open row. |
| `esc` | Close overlay. |
| `↑` / `↓`, `pgup` / `pgdn` | Move selection. |
| typing, `backspace` | Filter rows. |

In `/search`, typing updates the query live, `↑`/`↓` step across matches (wrapping), `pgup`/`pgdn` scroll the matched block, `enter` jumps to it in fullscreen, and `/return` jumps back.

## Slash commands

Drafts starting with a recognized `/name` run as commands; unrecognized `/paths` submit as normal prompt text. Press `/help`, `f1`, `ctrl+g`, or `?` (on an empty draft) for live commands and keys.

The tables below generate directly from `crates/plasma-tui-core/src/commands.rs`. Regenerate with `PLASMA_UPDATE_CHEATSHEET=1 cargo test -p plasma-tui-core --test commands` whenever commands change; CI fails if they drift.

<!-- commands:start (generated from crates/plasma-tui-core/src/commands.rs) -->

### App

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/help` | `ctrl+g` | client | Commands and keys. |
| `/exit` | - | client | Quit plasma. |
| `/settings` | - | client | Preferences, permissions, theme and skills. |

### Session

| Command | Key | Source | What it does |
| --- | --- | --- | --- |
| `/new` | - | client | Start a new session. |
| `/home` | - | client | Recent and active sessions. |
| `/sessions` | `ctrl+s` | client | Browse and switch sessions. |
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
| `/mcp [add\|import\|remove\|login\|logout <name>]` | - | client | Manage MCP servers. |
| `/connect [provider [key\|code]]` | - | client | Connect a model provider. |

<!-- commands:end -->

### Command notes

- `/new`: Detaches from the current conversation (keeping it saved); the next prompt opens a fresh session using the active agent and shared model default.
- `/settings` and `/theme`: Save preferences under `preferences.settings` in `state.toml` (`$XDG_STATE_HOME/plasma/state.toml`) without altering `config.toml` (except `permission mode` and `compact at`, which update global config live). CLI `--screen` flags still win for that launch.
- `/sessions`: Shows sessions across all directories newest first; press `tab` to filter to the current directory. Picking a session in another directory moves the client there (missing directories appear dimmed as `(missing)` and cannot be opened).
- `/cd <directory>`: Moves the active session (or next session's launch directory) at the next step boundary, expanding `~`, `$NAME`, and `${NAME}` (unset variables error).
- `/models` and `/effort`: `/models` refreshes provider catalogs and switches only the active session (fully qualified IDs like `/models provider/model` work even if uncached). A prompt rejected for lacking a model opens `/models` while keeping your draft. `/effort <level>` updates the current session and becomes the default for new sessions.
- `/goal`: `/goal <text>` activates a kernel-driven goal loop (`metadata.goal`) that instructs the model to end with a standalone `GOAL COMPLETE` line once done and verified. Normal turns without `GOAL COMPLETE` automatically continue (`Goal: continuing (n)`), pausing after two no-tool continuations or on error/interrupt. Manage with `/goal`, `/goal status`, `/goal pause`, `/goal resume`, or `/goal clear`, or click the status badge in fullscreen. Unavailable inside child sessions.
- `/undo` and `/redo`: `/undo` cancels the newest queued prompt, or interrupts an active turn and stages a revert returning the prompt to your draft. `/redo` clears the staged revert; sending a new prompt commits it.
- `/connect`: `/connect <provider> <key>` skips prompt history and stores credentials in `credentials/<provider>`. `/connect <provider>` starts OAuth or provider login (such as `chatgpt` loopback/redirect paste). `/connect custom <name> <base-url> [key]` adds an OpenAI-compatible `[providers.<name>]` entry to `~/.plasma/config.toml` immediately. Providers without explicit model entries query their documented `/models` API dynamically.
- `/export`: Writes `plasma-<session>.md` or `.json` into the temp directory and prints the path.

## Ids this client does not bind

**Tombstoned IDs (`reserved: true` in manifest):** Kept only so legacy configs parse cleanly; bound in no client: `session.tab.history.forward`, `session.child.next`, `session.child.previous`, `dialog.plugins.install`, `session.sidebar.toggle`, `which-key.toggle`, `which-key.layout.toggle`, `which-key.pending.toggle`, `which-key.group.previous`, `which-key.group.next`, `which-key.scroll.up`, `which-key.scroll.down`, `which-key.page.up`, `which-key.page.down`, `which-key.home`, `which-key.end`.

**Ignored IDs:** All remaining manifest IDs (`app.exit`, `plasma.settings`, `session.new`, `session.tab.*`, `session.quick_switch.*`, `terminal.toggle`, `mcp.list`, `diff.*`, `input.*`, `prompt.*`, `dialog.*`, etc.) parse quietly without effect. Several have slash-command equivalents (`/exit`, `/settings`, `/new`, `/mcp`), while tabs, terminal pane, diff viewer, stash, and timeline are not present in this client.
