# SuperCode TUI interface study

A short pass over what the TUI puts in front of the user: what this change cut, and what is still noise.
The rule behind it: a surface earns its place, and when it does not, it goes rather than getting smaller.

## Cut in this pass

- **Transcript indentation.** Assistant text, reasoning, tool rows and notices sat behind a 3-column
  left/right inset inside the pane's 2-column gutter. Content now starts at the pane gutter and uses
  the full width. The one remaining inset is the 1-column search-match gutter, which appears only while
  a row is the active search hit.
- **Bullet dots.** Completed tool rows no longer carry a `•` glyph. Work in flight keeps its spinner and
  failures keep `✗`; nothing decorates a finished call.
- **Tool runs.** A run of adjacent tool calls — reads and searches, writes, edits, commands — collapses
  into one summary row (`2 edits, 1 command`; click to expand the individual rows). A lone write, edit
  or command keeps its own row, and a pure exploration run keeps its detailed label
  (`Read a.ts, b.ts · Searched "retry"`).
- **The reasoning strip.** A finished thought renders no row: no `+ Thought · 3.4s` in the transcript.
  The thought is still reachable. The thinking toggle opens every thought in full, and session search
  (ctrl+x f) indexes reasoning text, so a match inside a thought opens its group and reveals the body.
  A thought still streaming keeps its one-line spinner. Message navigation skips thought-only replies
  and steps to the nearest message with visible text, so next/previous never dead-end.
- **`/workflow` and `/tasks`.** The slash commands (and `/wf`, `/workflows`) are gone. Workflow runs and
  the task/agent list stay reachable from the command palette (ctrl+p) and their keybinds.
- **The goal interface.** `/goal <condition>` sets the goal and starts work; `ctrl+x shift+g` deletes it.
  The goal dialog and the `status · accept · pause · resume · done · clear` verbs are gone. The prompt
  footer still shows the current goal, and completion stays with the agent's own goal tool.

## Still noisy (next candidates)

- **Duplicate entry points.** Many commands have both a slash name and a keybind: `/sessions` vs
  ctrl+o vs `ctrl+x l`, `/models` vs `ctrl+x m` vs f2, `/agents` vs `ctrl+x a` vs `ctrl+x o`,
  `/settings` vs `ctrl+x ,`, `/help` vs f1, `/new` vs `ctrl+x n`. Pick one visible surface per action.
- **Slash list length.** The autocomplete carries ~35 commands; several are one-shot views (`/context`,
  `/timeline`, `/status`, `/debug`) or unavailable stubs (`/share`) that could live in the palette only.
- **Per-tool glyphs.** Only `•` was removed; `✓ ✱ → ◈ ›` still prefix rows. A glyph should mean state
  (running, failed), not identity; the verb already names the tool.
- **Hint lines.** The prompt footer stacks goal, ultracode and queued-prompt text; the transcript adds
  "Press ctrl+b…", "jump to latest", "child session · esc parent". Each is informative once, noise after.
- **Status chrome.** The ctx/cost/path line under the prompt repeats what `/status` and `/context` show.

## Rules of thumb

- A row earns its line: no marker when nothing is running or broken.
- One summary row per run of calls, not one row per call.
- A command with a keybind is one surface, not two; don't add a slash name for something already bound.
- Live state (goal, ultracode) shows in exactly one place: the footer.
