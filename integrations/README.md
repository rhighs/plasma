# Editor integrations

Optional plugins that connect a running `plasma acp` process to Neovim or VS Code. They are not built or tested by the Rust workspace, ship no binary, and are not required to use Plasma.

Each plugin talks ACP v2 over stdio and starts a child MCP server that exposes a small, explicit set of editor tools: read live unsaved text, reveal a range beside the source, split the editor, open the file tree or picker, and apply a reviewed edit to an unsaved buffer. Tools are scoped to the project root, line-addressed and version-checked. Neither plugin exposes arbitrary editor commands, shell execution or Lua/JavaScript evaluation.

**These plugins are not a sandbox.** They constrain what Plasma can do *through the editor tools*, but Plasma's own configured tools and provider access are unchanged.

## Neovim

Copy `neovim/` into a runtimepath entry, or point your plugin manager at it. `:Plasma` opens the chat, `:PlasmaToggle` hides or restores it while keeping the session warm, `\a` or `Cmd+K` asks inline at the cursor (with multi-line input and prompt history), and `\m` lists actions. Live thinking, animated tool calls, plans, usage, and a source-line beacon render via theme-adaptive highlights; `require('plasma.status').text()` exposes live state for statuslines. In the chat buffer, `q` hides, `gy` yanks a code block or reply, `[[`/`]]` jump turns, and `gf`/`<CR>` jump to workspace `path:line` references. Tests run headless from the plugin directory.

## VS Code

The extension in `vscode/` is published nowhere; package it locally and install the VSIX. Open **Plasma** from the Activity Bar, press `Cmd+Alt+P` (`Plasma: Open Chat`), click the **Plasma** status bar item, or use `Cmd+K` to ask inline beneath selected lines. The sidebar chat streams thinking blocks, a live tool activity rail, docked plans, context usage, an active file/selection context pill, and workspace-confined `path:line` links with a subtle reveal highlight. Unit tests use `npm test`; `bash vscode/test-host/run.sh` runs an isolated extension-host check.

## State

Both plugins are thin clients. Model selection, reasoning effort, and provider configuration belong to the Plasma CLI and are changed through ACP `set_config_option`, so choices persist the same way as in the TUI. Session transcripts live only in the plugin; deleting the plugin removes them.
