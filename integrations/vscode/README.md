# Plasma Pair

In a trusted local project, select code and press **Cmd+K** (**Ctrl+K** elsewhere). Type your question and the reply streams beneath those lines with live step status and a subtle range indicator on the anchored code. Close the inline thread with its × button. Set `plasmaPair.inlineShortcut` to `false` if you want to keep VS Code’s original Cmd+K chord bindings; **Plasma: Ask Inline** still works from the command palette.

For a conversation, open **Plasma** from the Activity Bar, press **Cmd+Alt+P** (**Plasma: Open Chat**), click the **Plasma** status bar item, or type `@plasma` in VS Code Chat. The sidebar chat works without the Copilot Chat extension and preserves history per project across window reloads.

The chat view shows live state as Plasma works: a status indicator with elapsed time and context window usage, collapsible thinking blocks, a live tool activity rail with clickable workspace file locations, a docked plan checklist when Plasma tracks tasks, and clickable `path/to/file.ext:line` references inside replies. Code blocks include language labels and one-click copy.

A clickable context pill above the composer tracks your active file and selection (`file.js:12–28` or cursor line) automatically; click it to jump back to that range. Use **Attach** to add up to three extra project files. Switch modes with the segmented **ask** (answers only), **edit** (suggested patches for you to apply), and **explore** (paths and lines supporting the answer) control. **New** starts fresh, **Stop** or Esc cancels, ↑ and ↓ recall earlier prompts, and `/` opens a filterable command list.

Chat commands: `/new`, `/clear`, `/retry`, `/stop`, `/attach`, `/detach [file]`, `/settings`, `/actions`, `/ask`, `/edit`, `/explore`. The same actions are available in the command palette and **Plasma: Actions**; **Cmd+Alt+M** switches mode and **Cmd+Alt+W** runs **Show Me Why**, which asks for supporting paths and lines.

Replies stream as Markdown. Follow-up requests include recent messages from the same project; each turn starts a fresh Plasma process, not a long-lived CLI session. `@plasma /why` explores the code and `@plasma /settings` opens the settings picker. The extension does not use a VS Code language model to generate replies.

Try “Which test covers this selection?” or “Suggest a patch for this loop.” Plasma rejects editor-supplied MCP servers, so chat sends the captured text without connecting live editor tools. Click a workspace file link to open it yourself. The extension cannot grant tool permissions or answer question forms. For questions posted to the inbox, open `/questions` in the Plasma terminal UI. Closing a prompted session keeps its history there. The extension does not restrict Plasma's own configured tools; use it in trusted projects.

**Plasma: Settings** offers up to four models reported by your CLI. Set `plasmaPair.models` to restrict the list. The active model and reasoning effort sync automatically from Plasma sessions and appear in the chat toolbar and status bar; click the status bar item to open chat when idle or stop an active turn when running. **Plasma: Show Last Reply** reopens the most recent response. You can rebind every command in Keyboard Shortcuts.

Install the local VSIX using **Extensions: Install from VSIX…**. You need a configured Plasma CLI with ACP v2 support. If VS Code cannot find `plasma`, set **Plasma Pair: Executable** to its absolute path.

For development, open this folder in VS Code and run **Debug: Select and Start Debugging → Run Extension**. Run `npm test` for unit tests and `bash test-host/run.sh` for an isolated extension-host check.
