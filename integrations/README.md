# Editor integrations

Optional plugins that connect a running `plasma acp` process to Neovim or VS Code. They are not built or tested by the Rust workspace, ship no binary, and are not required to use Plasma.

Both plugins can send selected text, including unsaved changes. Without a selection, Neovim sends the file and cursor line; VS Code also includes nearby text. They use core ACP v2 chat over stdio with `mcpServers: []`: Plasma rejects editor-supplied servers. Ask for a suggested patch or a `path:line` reference. Apply edits and open files yourself; the model cannot use an editor bridge to change your buffer or layout.

Neither editor collects tool permissions or answers question forms. An unsupported permission request grants nothing. For questions that Plasma posts to its inbox, open `/questions` in the Plasma terminal UI. Plasma's own configured tools, provider access and permissions still apply; the plugins are not a sandbox.

## Neovim

Copy `neovim/` into a runtimepath entry, or point your plugin manager at it. `:Plasma` opens the chat, `:PlasmaToggle` hides or restores it while keeping the session warm, `\a` or `Cmd+K` asks inline at the cursor (with multi-line input and prompt history), and `\m` lists actions. Live thinking, animated tool calls, plans, usage, and a source-line beacon render via theme-adaptive highlights; `require('plasma.status').text()` exposes live state for statuslines. In the chat buffer, `q` hides, `gy` yanks a code block or reply, `[[`/`]]` jump turns, and `gf`/`<CR>` jump to workspace `path:line` references. Tests run headless from the plugin directory.

## VS Code

The extension in `vscode/` is published nowhere; package it locally and install the VSIX. Open **Plasma** from the Activity Bar, press `Cmd+Alt+P` (`Plasma: Open Chat`), click the **Plasma** status bar item, or use `Cmd+K` to ask inline beneath selected lines. The sidebar chat streams thinking blocks, a live tool activity rail, docked plans, context usage, an active file/selection context pill, and workspace-confined `path:line` links with a subtle reveal highlight. Unit tests use `npm test`; `bash vscode/test-host/run.sh` runs an isolated extension-host check.

## State

Configure providers in the Plasma CLI. Both plugins can select a model and reasoning effort from the choices Plasma reports. Plasma retains prompted sessions independently of the editor's local chat history.
