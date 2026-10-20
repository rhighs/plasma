# Settings

Open the settings page with `/settings`, `<leader>,` (Ctrl+X then `,`) or the command palette. It is a full page, not a dialog, and it is the only settings surface: every row writes the same config file you would edit by hand.

## Tabs

| Tab | What it edits | Written to |
| --- | --- | --- |
| General | session, input, alerts, terminal and debug settings | `~/.config/supercode/cli.json` |
| Appearance | theme, motion, tabs and diffs | `~/.config/supercode/cli.json` |
| Models | default model and model tiers | global `supercode.json` |
| Providers | built-in and custom OpenAI-compatible providers | global `supercode.json` plus the credential store |
| Agent | goal auto-continue and auto-complete, compaction, prompt suggestions and their model, subagent limits, Claude Code compatibility | global `supercode.json` |
| Workflows | verify commands, parallelism and task limits | global `supercode.json` |
| Hooks | shell hooks | global `supercode.json` |
| MCP | MCP servers | global `supercode.json` |
| Keys | every keybind, grouped | `keybinds` in `cli.json` |

TUI rows apply immediately. Server rows go through the running server, which reloads its config.

## Keys

- `←` / `→` switch tabs; `↑` / `↓` move between rows; `Tab` / `Shift+Tab` move between sections.
- `Enter` or `Space` changes the focused row: toggles flip, choices cycle or open a list, numbers and text open an input.
- Type anywhere to search every tab by label, description and keywords; `Enter` jumps to the match.
- `Esc` backs out of an input, a wizard step or the search, then closes the page.
- A `●` after a value marks a setting that differs from its default.

On the Keys tab, `Enter` captures the next key press as the new binding and `Backspace` resets it to the default.

## Providers

The Providers tab lists configured providers and adds custom ones through a wizard: API schema, base URL, API key, a connection test, the model list, then a name. API keys go to the credential store, never into a config file. Leaving the key step empty keeps the stored key; `Ctrl+D` clears it.

## Server-owned Codex and Claude harnesses

Codex and Claude Code harnesses are not GUI or TUI provider accounts. Their executable choice, profile reference, and
process lifecycle belong to the server's `harness` configuration. The clients show the server's semantic availability
and control its sessions through the normal client API; they do not start a local CLI, login flow, profile picker, or
credential import.

Profile references must be absolute paths on the server and are never sent back to a client. A malformed reference
shows `configuration-required` rather than being resolved relative to a project. See [server-owned harnesses](harnesses.md)
for the config shape, readiness states, recovery behavior, and the opt-in real-CLI test lane.

## Themes

The theme row on the Appearance tab opens a picker with live preview. `darkened` is the default and `brightened` is its light counterpart. After them the picker lists the built-in collection in alphabetical order: Ayu, Catppuccin, Dracula, Everforest, GitHub, Gruvbox, Kanagawa, Monokai, Night Owl, Nightfox, Nord, One Dark and One Light, Rosé Pine, Solarized and Tokyo Night. Theme files you add to a `themes/` directory in the global or project config directory come last; a file with a built-in's name replaces that built-in. Leaving the picker without choosing drops the preview. A `cli.json` that still names `supercode-dark` or `supercode-light` loads `darkened` or `brightened`. [themes.md](themes.md) lists each theme's id and where its colors come from.

## Defaults worth knowing

- A session goal keeps the session working toward it: after each run a bounded continue prompt starts the next turn (`goal.auto_continue`, on by default; set it to `false` to drive the work yourself). Set one with `/goal <condition>`.
- After each turn a fast model suggests your next prompt as dimmed text in the empty input; `tab` accepts it (`prompt_suggestion`, on by default; turn it off on the Agent tab). The Agent tab's Suggestion model row picks that model; unset uses a small model from the session's provider when one exists, then the session model.
- Supercode is always autonomous, so there is no permission prompt setting. An old `session.permissions` key in `cli.json` is ignored.
