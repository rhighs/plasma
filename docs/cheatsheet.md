# Cheatsheet

Every default keyboard shortcut and every slash command in the supercode TUI. The tables are generated from the source: keybind defaults from `packages/tui/src/config/keybind.ts`, fixed in-view keys from the components that register them, and slash commands from the `slash:` registrations under `packages/tui/src` plus the server commands in `packages/core/src/plugin/command.ts`.

## Reading this page

- **Keys are written the way the TUI prints them**: modifiers joined with `+`, a sequence separated by a space, and several alternatives separated by `, `. Arrow keys print as `↑ ↓ ← →`, Page Up/Down as `pgup` / `pgdn`, Delete as `del`, Return as `enter`.
- **The leader key is `ctrl+x`.** A binding written `<leader>b` in config prints as `ctrl+x b`: press `ctrl+x`, release it, then press `b`. After the leader you have 2 seconds to press the next key (`leader.timeout` in `cli.json`, in milliseconds). `escape` cancels a pending leader, `backspace` steps back one key.
- **Rebind** any row that has a keybind id on the settings page (Settings › Keys), or in `~/.config/supercode/cli.json`:

  ```jsonc
  {
    "keybinds": {
      "leader": "ctrl+a",
      "session.sidebar.toggle": "<leader>s,ctrl+alt+b",
      "session.share": "none"
    }
  }
  ```

  A value is one key, a comma-separated list, or `"none"` (or `false`) to unbind. Rows without an id are fixed keys inside one view.
- Some defaults share a key and depend on focus: `ctrl+x q` is both exit and the queued-prompts view, and `ctrl+b` is both cursor-left in the prompt and "send blocking tools to the background". `ctrl+c` interrupts a running session; when idle it clears prompt input. `ctrl+d` or `ctrl+x q` exits.
- `ctrl+p` opens the command palette, which lists every command with its current binding. `f1` opens the help sheet. `ctrl+alt+k` toggles the which-key panel, which lists the available bindings.

## Global

| Key | Action | Keybind id |
|---|---|---|
| `ctrl+d, ctrl+x q` | Exit the application | `app.exit` |
| `ctrl+p` | Command palette | `command.palette.show` |
| `f1` | Help sheet | `help.show` |
| `ctrl+x ,` | Settings page | `supercode.settings` |
| `ctrl+x s` | Status | `supercode.status` |
| `ctrl+x m` | Model picker | `model.list` |
| `f2` | Next recently used model | `model.cycle_recent` |
| `shift+f2` | Previous recently used model | `model.cycle_recent_reverse` |
| `ctrl+t` | Cycle model variants (reasoning effort) | `variant.cycle` |
| `ctrl+x a` | Agent picker | `agent.list` |
| `ctrl+x shift+m` | MCP servers | `mcp.list` |
| `ctrl+x e` | Open the prompt in your external editor (`$EDITOR`) | `prompt.editor` |
| `ctrl+x b` | Toggle the sidebar | `session.sidebar.toggle` |
| `ctrl+x t` | Toggle the terminal pane | `terminal.toggle` |
| `ctrl+x ↓` | Select a terminal | `terminal.select` |
| `ctrl+x ↑` | Close the terminal pane | `terminal.close` |
| `ctrl+x ←` | Focus the session pane | `pane.focus.left` |
| `ctrl+x →` | Focus the right pane | `pane.focus.right` |
| `ctrl+z` | Suspend the TUI (resume with `fg`) | `terminal.suspend` |
| `ctrl+alt+k` | Toggle the which-key panel | `which-key.toggle` |
| `ctrl+alt+shift+k` | Switch the which-key layout | `which-key.layout.toggle` |
| `ctrl+alt+shift+p` | Toggle the which-key pending preview | `which-key.pending.toggle` |
| `ctrl+alt+←, ctrl+alt+[` | Previous which-key group | `which-key.group.previous` |
| `ctrl+alt+→, ctrl+alt+]` | Next which-key group | `which-key.group.next` |
| `ctrl+alt+↑, ctrl+alt+p` | Scroll which-key up | `which-key.scroll.up` |
| `ctrl+alt+↓, ctrl+alt+n` | Scroll which-key down | `which-key.scroll.down` |
| `ctrl+alt+pgup` | Page which-key up | `which-key.page.up` |
| `ctrl+alt+pgdn` | Page which-key down | `which-key.page.down` |
| `ctrl+alt+home` | First which-key binding | `which-key.home` |
| `ctrl+alt+end` | Last which-key binding | `which-key.end` |

## Prompt and editing

`enter` sends the prompt and steers the running agent. `ctrl+x enter` queues it instead, so it is delivered after the current work. Slash commands, shell mode and `exit` cannot be queued.

| Key | Action | Keybind id |
|---|---|---|
| `enter` | Submit | `input.submit` |
| `tab` | Accept the suggested next prompt into the empty input | `prompt.suggestion.accept` |
| `ctrl+x enter` | Queue the prompt | `prompt.queue` |
| `shift+enter, ctrl+enter, alt+enter, ctrl+j` | Insert a newline (`shift+enter` and `ctrl+enter` only where the terminal reports them) | `input.newline` |
| `ctrl+c` | Clear the input when idle; interrupt instead while running | `prompt.clear` |
| `ctrl+v` | Paste from the clipboard | `prompt.paste` |
| `↑` / `↓` | Previous / next prompt from history | `prompt.history.previous`, `prompt.history.next` |
| `ctrl+x i` | View image attachments | `prompt.images.view` |
| `ctrl+x q` | Manage queued prompts | `session.queued_prompts` |
| `ctrl+u` | Undo a queued prompt (in the queue view) | `queued_prompt.undo` |
| `ctrl+d` | Delete a queued prompt (in the queue view) | `queued_prompt.delete` |
| `ctrl+d` | Delete a stash entry (in the stash list) | `stash.delete` |
| `←, ctrl+b` / `→, ctrl+f` | Cursor left / right | `input.move.left`, `input.move.right` |
| `↑` / `↓` | Cursor up / down in a multi-line prompt | `input.move.up`, `input.move.down` |
| `shift+←` / `shift+→` / `shift+↑` / `shift+↓` | Extend the selection | `input.select.left`, `.right`, `.up`, `.down` |
| `ctrl+a` / `ctrl+e` | Start / end of line | `input.line.home`, `input.line.end` |
| `ctrl+shift+a` / `ctrl+shift+e` | Select to start / end of line | `input.select.line.home`, `input.select.line.end` |
| `alt+a` / `alt+e` | Start / end of the wrapped (visual) line | `input.visual.line.home`, `input.visual.line.end` |
| `alt+shift+a` / `alt+shift+e` | Select to start / end of the visual line | `input.select.visual.line.home`, `input.select.visual.line.end` |
| `shift+home` / `shift+end` | Select to start / end of the whole prompt | `input.select.buffer.home`, `input.select.buffer.end` |
| `alt+f, alt+→, ctrl+→` | Word forward | `input.word.forward` |
| `alt+b, alt+←, ctrl+←` | Word backward | `input.word.backward` |
| `alt+shift+f, alt+shift+→` | Select word forward | `input.select.word.forward` |
| `alt+shift+b, alt+shift+←` | Select word backward | `input.select.word.backward` |
| `backspace, shift+backspace` | Delete the character before the cursor | `input.backspace` |
| `ctrl+d, del, shift+del` | Delete the character under the cursor | `input.delete` |
| `ctrl+w, ctrl+backspace, alt+backspace` | Delete the word before the cursor | `input.delete.word.backward` |
| `alt+d, alt+del, ctrl+del` | Delete the word after the cursor | `input.delete.word.forward` |
| `ctrl+k` | Delete to end of line | `input.delete.to.line.end` |
| `ctrl+u` | Delete to start of line | `input.delete.to.line.start` |
| `ctrl+shift+d` | Delete the line | `input.delete.line` |
| `ctrl+-, super+z` | Undo in the input | `input.undo` |
| `ctrl+., super+shift+z` | Redo in the input | `input.redo` |
| `super+a` | Select all | `input.select.all` |

### Shell mode

| Key | Action |
|---|---|
| `!` at the start of an empty prompt | Enter shell mode: the prompt runs as a shell command |
| `escape` | Leave shell mode |
| `ctrl+c` on an empty prompt | Leave shell mode |
| `backspace` at the start of the prompt | Leave shell mode |

### Autocomplete

| Key | Action | Keybind id |
|---|---|---|
| `↑, ctrl+p` / `↓, ctrl+n` | Previous / next suggestion | `prompt.autocomplete.prev`, `prompt.autocomplete.next` |
| `enter` | Choose the suggestion | `prompt.autocomplete.select` |
| `tab` | Complete the suggestion | `prompt.autocomplete.complete` |
| `escape` | Hide suggestions | `prompt.autocomplete.hide` |
| `ctrl+d` | Confirm the suggestion's destructive action, where it has one | none (fixed) |

## Prompt prefixes

| Type | What happens |
|---|---|
| `/` at the start of the prompt | Lists slash commands, server and custom commands, and skills. Known commands are highlighted as you type; an unknown one is marked. |
| `?/<command>` | Show help for one slash command, such as `?/fork`, without executing it. |
| `@` after a space or at the start | Lists files, skills, configured references and subagents. Choosing one attaches it to the prompt. |
| `@path#10` or `@path#10-20` | Attaches a file limited to line 10, or lines 10 to 20. |
| `@<agent>` | Hands the prompt to that subagent. |
| `@<skill>` | Loads that skill for this prompt. |
| `!` in an empty prompt | Shell mode (see above). |
| `exit`, `quit` or `:q` as the whole prompt | Exits supercode. |

## Session and transcript

| Key | Action | Keybind id |
|---|---|---|
| `ctrl+c` | Interrupt: stops generation, tools, foreground subagents, a retry wait or a pending question. `escape` remains back/close. | `session.interrupt` |
| `ctrl+x shift+r` | Retry now instead of waiting out a retry backoff | `session.retry` |
| `ctrl+b` | Send blocking tools to the background | `session.background` |
| `ctrl+x n` | New session | `session.new` |
| `ctrl+x l` | Session list | `session.list` |
| `ctrl+o` | Open a recent session or project | `open.menu` |
| `ctrl+x c` | Compact the session | `session.compact` |
| `ctrl+x u` | Undo the last prompt (files edited after it are kept) | `session.undo` |
| `ctrl+x r` | Redo | `session.redo` |
| `ctrl+x y` | Copy the last assistant message | `messages.copy` |
| `ctrl+x x` | Export the transcript | `session.export` |
| `ctrl+x f` | Search the transcript | `session.search` |
| `f3` / `shift+f3` | Next / previous search match | `session.search.next`, `session.search.previous` |
| `ctrl+x g` | Timeline: jump to any prompt | `session.timeline` |
| `ctrl+x [` / `ctrl+x ]` | Previous / next of your prompts | `session.message.user.previous`, `session.message.user.next` |
| `alt+end` | Your last prompt | `session.messages_last_user` |
| `pgup, ctrl+alt+b` / `pgdn, ctrl+alt+f` | Scroll one page | `session.page.up`, `session.page.down` |
| `ctrl+alt+u` / `ctrl+alt+d` | Scroll half a page | `session.half.page.up`, `session.half.page.down` |
| `ctrl+alt+y` / `ctrl+alt+e` | Scroll one line | `session.line.up`, `session.line.down` |
| `ctrl+g, home, alt+home` | First message | `session.first` |
| `ctrl+alt+g, end` | Last message | `session.last` |
| `←` / `→` | Previous / next child session (inside a subagent's session) | `session.child.previous`, `session.child.next` |
| `↑` | Go to the parent session (inside a subagent's session) | `session.parent` |
| `ctrl+x o` | Focus running child agents above the prompt; arrows select, `enter` opens, `escape` leaves. Click an agent to open it. | `agents.focus` |
| `ctrl+x p` | Workflow graph of the current run | none (fixed) |

### Composer panel (shells and terminals)

The panel under the prompt lists shell jobs and terminals. Running child agents (including teammates and workflow children) appear in a compact row directly above the prompt; `/tasks` retains the task history.

| Key | Action | Keybind id |
|---|---|---|
| `←` / `→` | Switch panel tab | none (fixed) |
| `escape`, `ctrl+c` | Close the panel | none (fixed) |
| `↑` / `↓` | Previous / next shell | `composer.shell.up`, `composer.shell.down` |
| `enter` | View shell output | `composer.shell.select` |
| `ctrl+d` | Kill the shell command | `composer.shell.kill` |
| `↑, k` / `↓, j` | Previous / next terminal | `composer.terminal.up`, `composer.terminal.down` |
| `enter` | Select the terminal | `composer.terminal.select` |

### Diff viewer

Open it with `/diff`.

| Key | Action | Keybind id |
|---|---|---|
| `escape, q` | Close | `diff.close` |
| `j, ↓` / `k, ↑` | Move down / up | `diff.down`, `diff.up` |
| `pgdn, ctrl+f` / `pgup, ctrl+b` | Page down / up | `diff.page.down`, `diff.page.up` |
| `ctrl+d` / `ctrl+u` | Half page down / up | `diff.half_page.down`, `diff.half_page.up` |
| `g g, home` / `shift+g, end` | Start / end of the diff | `diff.first`, `diff.last` |
| `]` / `[` | Next / previous hunk | `diff.next_hunk`, `diff.previous_hunk` |
| `n, alt+↓` / `p, alt+↑` | Next / previous file | `diff.next_file`, `diff.previous_file` |
| `b` | Toggle the file tree | `diff.toggle_file_tree` |
| `s` | Toggle single-patch view | `diff.single_patch` |
| `d` | Switch diff source | `diff.switch_source` |
| `v` | Split or unified view | `diff.toggle_view` |
| `m` | Mark the file reviewed | `diff.mark_reviewed` |
| `?` | More diff shortcuts | `diff.help` |

## Navigation and tabs

Session tabs are on when `tabs.mode` is `on`, or `auto` (the default) and the terminal supports them. Without tabs, `ctrl+x 1` to `ctrl+x 9` switch to the session in that quick slot instead (`session.quick_switch.1` … `.9`).

| Key | Action | Keybind id |
|---|---|---|
| `ctrl+tab, alt+↓` | Next tab | `session.tab.next` |
| `ctrl+shift+tab, alt+↑` | Previous tab | `session.tab.previous` |
| `alt+shift+↓` / `alt+shift+↑` | Next / previous unread tab | `session.tab.next_unread`, `session.tab.previous_unread` |
| `ctrl+x 1` … `ctrl+x 9`, `ctrl+1` … `ctrl+9` | Tab 1 to 9 | `session.tab.select.1` … `.9` |
| `ctrl+x 0, ctrl+0` | Tab 10 | `session.tab.select.10` |
| `ctrl+x w` | Close the tab | `session.tab.close` |
| `ctrl+shift+t` | Reopen the last closed tab | `session.tab.reopen` |
| `ctrl+i` | Forward in tab history | `session.tab.history.forward` |
| `escape`, `ctrl+c` | Close the tab menu | none (fixed) |

## Pickers and sheets

Pickers (models, sessions, agents, themes, workflows, tasks) open as bottom sheets. Type to filter.

| Key | Action | Keybind id |
|---|---|---|
| `↑, ctrl+p` / `↓, ctrl+n` | Previous / next item | `dialog.select.prev`, `dialog.select.next` |
| `pgup` / `pgdn` | Page up / down | `dialog.select.page_up`, `dialog.select.page_down` |
| `home` / `end` | First / last item | `dialog.select.home`, `dialog.select.end` |
| `enter` | Choose | `dialog.select.submit` |
| `enter` | Submit a text prompt | `dialog.prompt.submit` |
| `tab` / `shift+tab` | Next / previous footer action | none (fixed) |
| `alt+↑` / `alt+↓` | Previous / next section, where the list has sections | none (fixed) |
| `escape`, `ctrl+c` | Close (the first `escape` clears a mouse selection) | none (fixed) |
| `ctrl+a` | Model picker: open the provider list | `model.dialog.provider` |
| `ctrl+f` | Model picker: favorite or unfavorite | `model.dialog.favorite` |
| `ctrl+f` | Session list: pin or unpin | `session.pin.toggle` |
| `ctrl+r` | Session list: rename | `session.rename` |
| `ctrl+d` | Session list: delete | `session.delete` |
| `ctrl+a` | Session list: this directory or all projects | none (fixed) |
| `→` / `←` | Open menu: show a project's worktrees / back to projects | none (fixed) |
| `ctrl+n` | Open menu: new worktree | none (fixed) |
| `ctrl+a` | Worktrees: new worktree | `dialog.move_session.new` |
| `ctrl+m` | Worktrees: move the session here | `dialog.move_session.move` |
| `ctrl+d` | Worktrees: delete | `dialog.move_session.delete` |
| `ctrl+r` | Worktrees: refresh | `dialog.move_session.refresh` |
| `tab` | Worktree name: generate one | `dialog.worktree.generate` |
| `space` | MCP list: enable or disable a server | `dialog.mcp.toggle` |
| `ctrl+r` | MCP list: restart a server | `dialog.mcp.restart` |
| `ctrl+r` / `ctrl+d` | Integrations: rename / delete an account | `dialog.integration.rename`, `dialog.integration.delete` |
| `enter` | Plugins: enable or disable | `plugins.toggle` |
| `space` | Plugins: view the error | `dialog.plugins.error` |
| `shift+i` / `ctrl+u` / `ctrl+r` | Plugins: install / update / check for updates | `dialog.plugins.install`, `dialog.plugins.update`, `dialog.plugins.check` |
| `ctrl+f` | Permission prompt: fullscreen | `permission.prompt.fullscreen` |
| `y` / `n` | Confirm dialog: yes / no (`←` / `→` and `enter` also work) | none (fixed) |
| `↓, j` / `↑, k`, `pgdn` / `pgup` | Help sheet: scroll | none (fixed) |
| `c` | `/btw` answer: copy it | none (fixed) |
| `f`, `ctrl+x f` | `/btw` answer: fork the question and answer into a new session | `btw_fork` (`ctrl+x f`) |
| `↑` / `↓`, `pgup` / `pgdn`, `home` / `end` | Shell output: scroll; `end` follows the output | none (fixed) |

## Settings page

Open it with `/settings` or `ctrl+x ,`. The footer shows the keys for the current state.

| Key | Action |
|---|---|
| `←` / `→` | Previous / next tab (adjusts a number row when one is focused) |
| `↑` / `↓` | Previous / next row |
| `tab` / `shift+tab` | Next / previous section |
| `enter`, `space` | Change the row: flip a toggle, cycle or open a choice, edit a number or text |
| any text | Search every tab; `enter` jumps to the match, `escape` clears the search |
| `escape` | Back out of an input, a wizard step or the search, then close the page |
| Keys tab: `enter` | Capture the next key press as the new binding |
| Keys tab: `backspace` | Reset the binding to its default |
| Providers tab: `enter` | Open the provider |
| Providers tab: `ctrl+t` / `ctrl+d` | Disable or enable / remove a custom provider |
| Provider wizard: `space` | Include or exclude a model |
| Provider wizard: `ctrl+d` | Clear the stored API key |
| Command lists (hooks, verify): `a` / `d` | Add / remove a command |
| Command lists: `shift+↑` / `shift+↓` | Move a command up / down |

## Workflows view

Open the pipeline graph with `/workflow status` or `ctrl+x p` while a run exists.

| Key | Action |
|---|---|
| `←, h` / `→, l` | Previous / next stage |
| `enter` | Open the stage's agents; `enter` again opens the selected agent's session |
| `↑, k` / `↓, j` | Previous / next agent inside a stage |
| `escape` | Back to the stage row, then back to the session |
| `p` | Pause, or resume a paused run |
| `r` | Retry from the failed step |
| `x` | Cancel the run |

## Agent tree

The running agents are listed under the transcript. Focus them with `ctrl+x o`.

| Key | Action |
|---|---|
| `↑, k` / `↓, j` | Previous / next agent |
| `enter` | Open the agent's session |
| `escape` | Leave the list |

## Slash commands

Type `/` at the start of the prompt. Commands marked "session" work only inside a session.

| Command | Aliases | What it does | Arguments |
|---|---|---|---|
| `/agents` | | Agent picker | |
| `/btw` | | Ask a one-shot side question from the session's context; press `f` in the answer to fork it into a new session | `<question>` (optional; asks if omitted) |
| `/cd` | | Change the working directory | `<dir>` (required; `~` expands) |
| `/clear` | | Close the current tab and start fresh on the home screen, keeping the model and agent | |
| `/compact` | | Compact the session (session) | |
| `/connect` | | Connect a provider or integration | |
| `/context` | | Break down what fills the context window (session) | |
| `/copy` | | Copy the session transcript (session) | |
| `/debug` | | Debug info | |
| `/diff` | | Diff viewer | |
| `/editor` | | Edit the prompt in `$EDITOR` | |
| `/exit` | `/quit`, `/q` | Exit | |
| `/export` | | Export the transcript as Markdown or JSON (session) | |
| `/fork` | | Fork the session from a message (session) | |
| `/goal` | | Show or change the session goal (session). See below. | `<condition>`, `set`, `status`, `accept`, `pause`, `resume`, `done`, `clear` |
| `/help` | | Help sheet | |
| `/init` | | Guided `AGENTS.md` setup (server command) | extra instructions (optional) |
| `/models` | | Model picker | |
| `/new` | | New session | |
| `/open` | `/projects`, `/project` | Open a recent session or project | |
| `/plugins` | | Plugin manager | |
| `/redo` | | Redo after an undo (session) | |
| `/reload` | | Reload configuration | |
| `/rename` | | Rename the session; an empty title regenerates it (session) | `<title>` (optional; opens a dialog if omitted) |
| `/restart` | | Restart the background service (only when the TUI manages it) | |
| `/review` | | Review changes; uncommitted changes by default (server command) | `<commit>`, `<branch>` or `<pr>` (optional) |
| `/search` | | Search the transcript (session) | |
| `/sessions` | `/resume`, `/continue` | Session list | |
| `/settings` | | Settings page | |
| `/skills` | | Skill picker | |
| `/status` | | Status | |
| `/tasks` | | Open the session of any task, subagent or teammate | |
| `/terminal` | | New terminal in the terminal pane | |
| `/themes` | | Theme picker | |
| `/timeline` | | Jump to any prompt (session) | |
| `/undo` | | Undo the last prompt (session) | |
| `/variants` | `/thinking`, `/effort` | Model variant picker | |
| `/workflow` | `/wf` | Start or control a workflow. See below. | `<name> [task]`, `run <name> [task]`, `pause`, `resume`, `retry`, `cancel`, `status` |
| `/workflows` | | List this session's runs and open one | |
| `/ultracode` | | Toggle ultracode for the session (each substantive task is planned as a workflow) | `on`, `off` |
| `/worktrees` | | Manage worktrees and move the session between them | |

`/share` and `/unshare` are registered but only report that sharing is not available. Custom commands (`command/*.md` in your config directories) and MCP prompts also appear in the `/` list; an MCP prompt is named `<server>:<prompt>`.

### `/workflow`

| Form | What it does |
|---|---|
| `/workflow` | Pick a workflow, then describe the task (optional when a goal is set) |
| `/workflow <name> [task]` | Start the named workflow, for example `/workflow ultra add a --json flag` |
| `/workflow run <name> [task]` | Start a workflow whose name collides with a control word |
| `/workflow pause` | Pause the current run |
| `/workflow resume` | Resume a paused run; finished steps replay from the journal |
| `/workflow retry` | Re-run a failed run from its failed step |
| `/workflow cancel` | Cancel the run |
| `/workflow status` | Open the pipeline graph |

The workflow page shows phases on the left and agents on the right: `p` pause/resume, `r` retry, `x` stop, `s` save a dynamic run's script as a named workflow, `enter` open the selected agent's session.

### `/ultracode`

Type `ultracode` in a prompt and the agent writes a workflow for that task and runs it instead of working through it inline. `/ultracode` keeps that on for the session (`/ultracode off`, `/effort high`, or `/effort ultracode` also work); the footer shows an `ultracode` badge while it is on. The mode is session-only. Saved scripts land in `.supercode/workflows/` (project) or `~/.config/supercode/workflows/` (global). See `docs/workflows.md`.

### `/goal`

Set a completion condition and the session keeps working toward it, starting a new turn after each one, until it is
met, you stop it, or the continuation allowance runs out. While a goal is active the prompt footer shows `◎ goal: …`
with how long it has been running. The agent records met evidence for every criterion, then ends its completion reply
with `GOAL COMPLETE` on its own line; the harness closes the goal. The `goal` tool also offers `complete` once every
criterion is met. Without criteria, neither agent path can complete it. `goal.auto_complete` closes it as soon as all
criteria are met, without a completion claim.

| Form | What it does |
|---|---|
| `/goal` | Show the goal, its criteria, evidence and running time; asks for a condition when none is set |
| `/goal <condition>` (or `/goal set <condition>`) | Set the goal and start working toward it |
| `/goal status` | Show the goal |
| `/goal accept <criterion>` | Add an acceptance criterion |
| `/goal pause` | Pause an active goal |
| `/goal resume` | Resume a paused or completed goal and continue working |
| `/goal done` (or `complete`) | Mark the goal completed |
| `/goal clear` (or `stop`, `off`, `reset`, `none`, `cancel`) | Remove the goal |

Goals apply to the top-level session, not to a subagent's session. Auto-continue is on by default
(`goal.auto_continue: false` hands the pacing back to you) and skips a turn while background subagents, teammates or
workflows are still running.

## Unbound by default (bind in settings › Keys)

These commands exist but have no default key. Most are also in the command palette (`ctrl+p`).

| Keybind id | Action |
|---|---|
| `app.debug` | Toggle the debug panel |
| `app.console` | Toggle the console |
| `app.scrap` | Open the scrap screen |
| `app.toggle.animations` | Toggle animations |
| `app.toggle.file_context` | Toggle file context |
| `app.toggle.diffwrap` | Toggle diff wrapping |
| `app.toggle.paste_summary` | Toggle paste summaries |
| `service.restart` | Restart the service |
| `location.reload` | Reload configuration |
| `diff.open` | Open the diff viewer |
| `theme.switch` | Theme picker |
| `session.toggle.scrollbar` | Toggle the session scrollbar |
| `supercode.debug` | Debug info |
| `session.copy` | Copy the transcript |
| `session.copy.id` | Copy the session ID |
| `session.move` | Manage worktrees |
| `session.tab.history.back` | Back in tab history |
| `session.fork` | Fork the session |
| `session.share` / `session.unshare` | Share / unshare (not available) |
| `session.context` | Context breakdown |
| `session.goal` | Session goal |
| `session.aside` | Side question (`/btw`) |
| `session.cd` | Change directory |
| `session.toggle.exploration_grouping` | Toggle grouping of related tool calls |
| `session.verbosity.cycle` | Cycle transcript verbosity |
| `session.message.next` / `session.message.previous` | Next / previous message |
| `session.toggle.thinking` | Show or hide thinking blocks |
| `model.cycle_favorite` / `model.cycle_favorite_reverse` | Next / previous favorite model |
| `mcp.list` | MCP servers |
| `provider.connect` | Connect a provider |
| `agent.cycle` / `agent.cycle.reverse` | Next / previous agent |
| `variant.list` | Variant picker |
| `prompt.submit` | Submit the prompt (in addition to `input.submit`) |
| `prompt.editor_context.clear` | Clear editor context |
| `prompt.skills` | Skill picker |
| `prompt.stash` / `prompt.stash.pop` / `prompt.stash.list` | Stash the prompt / pop it / list stashes |
| `input.buffer.home` / `input.buffer.end` | Start / end of the whole prompt |
| `terminal.title.toggle` | Toggle the terminal title |
| `plugins.list` / `plugins.install` | Plugin manager / install a plugin |

`diff.toggle`, `diff.expand`, `diff.expand_all`, `diff.collapse` and `diff.switch_focus` are kept only so old configs still load; they do nothing.
