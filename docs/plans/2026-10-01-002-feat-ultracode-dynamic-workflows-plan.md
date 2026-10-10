# Ultracode: dynamic workflows and automatic orchestration

## Goal

Bring Claude Code's **ultracode** capability to Supercode:

1. The agent writes a workflow script for a task on the fly and starts it; the runtime executes it in the
   background while the session stays responsive.
2. The user can ask for this per prompt with the keyword `ultracode`, or turn it on for a whole session
   (`/ultracode`, `/effort ultracode`) so every substantive task is planned as a workflow.
3. Runs are visible, pausable, resumable, and can be **saved** as a reusable named workflow.

## What already exists

- `packages/core/src/workflow.ts`: persistent step engine with replay-on-resume, `task`, `parallel`, `shell`,
  `verify`, `approve`, `criterion`, `message`, `step`, `phase`, `log`, `fail`; worktree isolation; bounded
  concurrency (`workflow.max_parallel`) and task budget (`workflow.max_tasks`).
- Static workflows from `.supercode/workflows/*.ts` plus the built-in `ultra`.
- The `workflow` tool (list/start/status/cancel) and `SessionOrchestration` instructions.
- TUI: `/workflow` command, `WorkflowPage` (stage graph, drill-down agents with model/tokens/time), inline
  progress line, sidebar task tree, toasts.
- Server/Protocol `server.workflow` group; generated client.

## Decisions

### 1. Dynamic scripts

- `Workflow.start` accepts `script` (module source) or `path` (existing file) in addition to `workflow` (name).
- Inline source is written to `<global.data>/workflows/<runID>.ts` before the run starts; the run stores
  `source: "dynamic"` and `path`.
- Scripts are TypeScript/JavaScript modules:
  - `export const meta = { name, description?, phases?: [{ title, detail? }] }`
  - `export default async (ctx) => { ... return summary }`
  - Existing shapes keep working: `export default function`, `export default { description, run }`,
    `workflow(name, fn)`.
- Declared phases pre-create `pending` phase steps in order, so the UI shows the whole plan up front; a
  `ctx.phase(title)` call consumes the matching pending step (same generated id) instead of appending.
- `resume`/`retry`/restart recovery load a dynamic run from its stored `path`, not by name.

### 2. New primitives

- `ctx.pipeline(items, ...stages)`: every item flows through the stages in order with no barrier between
  stages; stage signature `(previous, item, index)`. Item concurrency is bounded by `workflow.max_parallel`.
  Each stage call is a persisted step with a stable id (`pipeline.<item>.<stage>`), so a resume replays it.
- `ctx.task({ schema })`: a JSON Schema object; the engine validates the parsed reply and retries with a
  correction prompt (2 retries), then fails the step (or returns a failed result with `optional`). `json: true`
  keeps its current parse-only behavior. The validator covers the subset used by workflow authors: `type`,
  `properties`, `required`, `items`, `enum`, `const`, `minimum`, `maximum`, `minLength`, `maxLength`,
  `pattern`, `additionalProperties` (ignored), `anyOf`, `oneOf`.

### 3. Save

- New endpoint `workflow.save` (`POST /api/workflow/:runID/save`, payload `{ name?, scope: "project" | "global" }`).
- Reads the run's script and writes it to `<project root>/.supercode/workflows/<name>.ts` or
  `<global.config>/workflows/<name>.ts`; returns the new `Workflow.Definition`.
- TUI: `s` on the workflow page prompts for a name and a scope, then toasts the saved command.
- Only runs with a script path can be saved.

### 4. Ultracode trigger and mode

- The workflow instructions gain the rule: a user message containing the keyword `ultracode` means "author a
  dynamic workflow for this task and start it instead of working inline".
- Session metadata `ultracode: true` turns on the mode. Core renders an instruction entry for it: plan a
  dynamic workflow for each substantive task (understand → do → verify), keep routine work inline.
- TUI: `/ultracode` toggles it, `/ultracode off` and `/effort high` clear it, `/effort ultracode` sets it.
  A footer badge shows the mode.
- Session-scoped only: never persisted to config.

### 5. Size guideline

- `workflow.size`: `small` (<5 agents), `medium` (<15), `large` (<50), `unrestricted`. Default `medium`.
- Rendered in the workflow instructions so the authoring model aims for the configured scale.
- Settings registry entry added.

### 6. TUI

- `/workflows`: picker over the session's runs (running first, then recent), opening the workflow page.
- Workflow page: wide layout with phases on the left (number, status, agent counts, elapsed) and the selected
  phase's agents on the right (title, agent, model, tokens, elapsed) plus the existing drill-down; header shows
  the run name, description, agent count and elapsed; footer adds `s save` for dynamic runs.
- Keyword highlight for `ultracode` in the prompt if the editor exposes highlighting cheaply; otherwise the
  keyword still works (the model sees it) and only the footer badge marks the mode.

## Files

- `packages/schema/src/workflow.ts`: `Source` + `"dynamic"`, `Run.path`.
- `packages/schema/src/config/workflow.ts`: `size`.
- `packages/core/src/workflow.ts`: dynamic start, meta phases, `pipeline`, schema validation, save, launch by path.
- `packages/core/src/workflow/loader.ts`: `meta` support.
- `packages/core/src/workflow/api.ts`: option types.
- `packages/core/src/tool/plugin/workflow.ts`: `script`/`path`/`save`, authoring guide in the description.
- `packages/core/src/session/orchestration.ts`: keyword rule, size guideline, ultracode instruction entry.
- `packages/protocol/src/groups/orchestration.ts`, `packages/server/src/handlers/orchestration.ts`.
- `packages/client`: regenerate (`bun run generate`).
- `packages/tui/src/feature-plugins/orchestration/*`: save, `/workflows`, `/ultracode`, layout.
- `packages/tui/src/feature-plugins/prompt/footer.tsx`: ultracode badge.
- `docs/workflows.md`: authoring guide, ultracode usage, save.
- Tests: `packages/core/test/workflow.test.ts` (dynamic start, meta phases, pipeline, schema validator, save),
  TUI tests for the new commands and page.

## Acceptance

- A dynamic script started through the tool/API runs, persists its script, resumes from the stored path, and
  shows its declared phases in the UI.
- `pipeline` and schema-validated `task` work and replay on resume.
- `workflow.save` writes a runnable named workflow.
- The `ultracode` keyword and mode change the session instructions; the TUI can toggle the mode.
- `bun run check` passes; core workflow tests and TUI tests pass.
- End to end: a small dynamic workflow started in this repository completes and reports back.

## Out of scope

- Claude Code script-format compatibility (top-level `agent()`/`parallel()` globals with top-level `await` and
  `return`): Supercode scripts keep the `export default (ctx) => ...` shape.
- Per-agent reasoning-effort overrides in scripts (use model tiers or `provider/model#variant`).
- Nested sub-workflow calls.
