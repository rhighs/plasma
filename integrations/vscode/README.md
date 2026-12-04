# Plasma Pair

In a trusted local project, select code and press **Cmd+K** (**Ctrl+K** elsewhere). Type your question and the reply streams beneath those lines. Close the inline thread with its × button. Set `plasmaPair.inlineShortcut` to `false` if you want to keep VS Code’s original Cmd+K chord bindings; **Plasma: Ask Inline** still works from the command palette.

For other actions, right-click and choose **Plasma: Actions**. **Show Me Why** asks Plasma to find supporting code or tests and highlight the relevant lines beside you. **Ask About This Code** accepts your own question without opening chat.

For a conversation, use **Plasma: Open Chat** (Cmd+Alt+P) or type `@plasma` in VS Code Chat. The panel works without the Copilot Chat extension and keeps its history per project across window reloads.

The panel has three modes, shown as toggles: **ask** (answers only), **edit** (changes need approval and stay unsaved), and **explore** (shows evidence, never edits). **New** starts over, **Stop** or Esc cancels, and each reply has Copy and Retry. **Attach** adds up to three project files as context; the current selection is always sent automatically. While typing, ↑ and ↓ recall earlier prompts and `/` opens a filterable command list.

Panel commands: `/new`, `/retry`, `/stop`, `/attach`, `/detach [file]`, `/settings`, `/actions`, `/ask`, `/edit`, `/explore`. Anything else is sent to Plasma. The same actions are available as **Plasma:** commands in the palette and in **Plasma: Actions**; Cmd+Alt+M switches mode and Cmd+Alt+W runs Show Me Why.

Replies stream as Markdown. Follow-up requests include recent messages from the same project; each turn starts a fresh Plasma process, not a long-lived CLI session. `@plasma /why` explores the code and `@plasma /settings` opens the settings picker. The extension doesn't use a VS Code language model to generate replies.

Try “Open the related test beside me,” “Split this editor vertically,” or “Edit this file without moving my cursor.” Edits use live, version-checked text, require confirmation and do not save the file. The editor tools are scoped to this project, but they are not a sandbox for the Plasma CLI or its other tools. Only use the extension in projects you trust.

**Plasma: Settings** offers up to four models reported by your CLI. Set `plasmaPair.models` to restrict the list. Plasma can remember your model and effort choices in subsequent sessions. Click the spinning status item to stop a request; **Plasma: Show Last Reply** reopens the most recent response. You can rebind every command in Keyboard Shortcuts.

Install the local VSIX using **Extensions: Install from VSIX…**. You need a configured Plasma CLI with ACP v2 support. If VS Code cannot find `plasma`, set **Plasma Pair: Executable** to its absolute path.

For development, open this folder in VS Code and run **Debug: Select and Start Debugging → Run Extension**. Run `npm test` for unit tests and `bash test-host/run.sh` for an isolated extension-host check.
