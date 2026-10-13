---
title: Tabs Restore, New Spinner, New Identity Mark, and Workflow UX Plan
type: feat
status: active
date: 2026-10-13
---

# Tabs Restore, New Spinner, New Identity Mark, and Workflow UX Plan

## Summary

Four user-decided changes on top of the chrome cut: bring the old tab strip back in full, replace the braille spinner with an arc spinner, replace the ◆ identity mark with `›`, and give dynamic workflows a real surface — a searchable launcher, a navigable run view, save/reuse ergonomics, and a cross-session run history.

The last pass cut the strip's machinery (numbers mode, pulse sweep, glow, marquee, shimmer) and the ◆ mark is the product's identity glyph across fourteen call sites. Both come back / change as a coherent whole, so the tests that pin the old glyph move with them.

---

## Requirements

- R1. The horizontal tab strip returns to its pre-cut behaviour: numbered/status cells (`tabs.indicators` with `status` and `numbers` modes), the running sweep, unread glow, hover marquee, title shimmer, and the per-tab background tint. Only the strip's *implementation* changed in the cut; the vertical rail stays deleted.
- R2. The default spinner is the arc set `◜ ◝ ◞ ◟` at a calmer cadence, used by the prompt, the strip indicator, the compaction row and the CLI timeline. The braille set stays available as a named option for the strip.
- R3. The identity mark becomes `›`: prompt caret, logo mark, dialog markers, settings page, notices, and the orchestration running glyph (which moves to `◐`). The live-line pulse becomes a dot ramp (`· • ● •`) so the "working" indicator does not read as the prompt marker.
- R4. A workflow launcher dialog: searchable list of built-in, global and project workflows with name, description, source and phases; enter runs it with an input prompt pre-filled with the last input used for that workflow.
- R5. A run navigator: the workflow page walks phases and steps with live status, shows the selected step's detail (title, state, attempt, error/result), opens the step's agent session, and keeps the existing pause/resume/retry/cancel/save actions.
- R6. Save and reuse: a palette entry saves a dynamic run's script at any time (name + project/global scope), and a saved workflow can be re-run from the launcher with its remembered input.
- R7. Cross-session run history: the launcher lists recent runs across sessions (status, workflow, age, input) and can open one.
- R8. Protocol additions follow Schema → Protocol → Server → generated Client, with the generated client rebuilt from `packages/client` and no new TUI dependency on Core or Server.
- R9. `bun run check` passes, `packages/tui`/`packages/cli`/`packages/plugin` suites pass, and the tmux smoke run still passes.

---

## Scope Boundaries

**In scope:** the tab strip restore, the spinner frame set, the identity mark, and the four workflow surfaces above.

**Deferred to Follow-Up Work:** workflow *editing* in the TUI (writing scripts in-app), workflow scheduling/triggers, and any change to how the workflow runtime executes steps.

**Outside this product's identity:** re-introducing the vertical tab rail or the session sidebar.

---

## Key Technical Decisions

**D1. Restore the strip by re-applying the pre-cut code, not by reverting commits.** `bed34cc750` mixed the sidebar/rail removal with the strip restyle, and the review commit pruned the strip's helpers. The strip's own modules (`tab-pulse.tsx`, `title-shimmer.tsx`, `util/marquee.ts`) come back whole from `c8c0af99d4`; the strip internals are re-applied to the rail-free `session-tabs.tsx` by hand so the vertical code stays deleted. The house `Spinner` stays (no `opentui-spinner`), so the restored `TabIndicator` calls it instead of the old registered intrinsic.

**D2. `tabs.indicators` returns** with both modes and its settings row; `sessionTabNumberLabel` and the tab-only helpers come back with their tests.

**D3. One spinner frame source.** `SPINNER_FRAMES` becomes the arc set; `TAB_SPINNERS.arcs` aliases it and `dots` keeps braille as an option. The CLI timeline copies the arc set (it deliberately does not import TUI theme/config).

**D4. The mark is one constant plus a state family.** `logo.ts` owns the mark; `progress/format.ts` owns `GLYPH` and `PULSE`. Running/active states use `◐` rather than the mark, because a state glyph should describe state, not identity.

**D5. Workflow definitions carry their phases.** `Workflow.Definition` gains `phases?: readonly { title, detail? }[]`, filled by the same loader pass that already fills a missing description (the core loads file-backed definitions there today). No new load cost beyond what the endpoint already pays.

**D6. Cross-session history uses the existing core query.** `Workflow.list` already treats `sessionID` as optional; the protocol gains `GET /api/workflow` with optional `sessionID`/`limit` query params instead of a new query path in core.

**D7. The launcher is a plugin-owned dialog** in the orchestration feature plugin, rendered through the existing dialog host, so it can be reached from the palette, from `ctrl+x p`'s page, and from the run navigator without new plumbing.

---

## Implementation Units

### U1. Restore the tab strip machinery

**Goal.** The strip looks and behaves as it did before the cut, minus the vertical rail.

**Requirements.** R1, D1, D2

**Files.** `packages/tui/src/component/session-tabs.tsx`, `packages/tui/src/component/tab-pulse.tsx` (restore), `packages/tui/src/component/title-shimmer.tsx` (restore), `packages/tui/src/util/marquee.ts` (restore), `packages/tui/src/context/session-tabs-model.ts`, `packages/tui/src/config/index.tsx`, `packages/tui/src/component/settings/registry-tui.ts`, tests: `test/component/session-tabs-status.test.tsx`, `test/component/tab-pulse.test.tsx`, `test/component/title-shimmer.test.ts`, `test/util/marquee.test.ts`, `test/config-v2.test.tsx`, `test/component/settings-tui.test.tsx`

**Approach.** Restore the three modules and their tests from `c8c0af99d4`; re-apply `TabIndicator`, `tabFeedbackColor`, `glowTextColor`, `createGlowLevel`, `createNumberIgnition`, `fadeTitleColor`, `createMarquee`/`createTabMarquee`, the strip constants and the old per-tab render to the current file, wiring the indicator to the house `Spinner`. Restore `tabs.indicators` (schema, resolved, settings row), `sessionTabNumberLabel`, and the `numbers` prop threading. The strip keeps the new 2-row underline? **No** — the old strip is 1 row; the underline goes.

**Test scenarios.** The old status test's assertions return (indicator glyph per state, glow span spread, numbers mode colours, context-menu offsets, spinner colour) adapted to horizontal-only; the numbers-mode config test returns; `marquee`/`tab-pulse`/`title-shimmer` unit tests return; render budget still holds.

**Verification.** Strip renders numbered/status cells with motion; no vertical rail code; typecheck and tests green.

---

### U2. Arc spinner

**Goal.** No braille dots anywhere.

**Requirements.** R2, D3

**Files.** `packages/tui/src/component/spinner-frames.ts`, `packages/tui/src/component/spinner.tsx`, `packages/tui/src/component/session-tabs.tsx`, `packages/cli/src/ui/timeline.tsx`, tests: `test/component/spinner.test.tsx`, `test/render-budget.test.tsx`

**Approach.** `SPINNER_FRAMES = ["◜","◝","◞","◟"]`, house interval 120 ms, `TAB_SPINNERS` keeps `dots` (braille), `quadrants`, `line` and aliases `arcs` to the default. CLI timeline uses the arc set.

**Test scenarios.** Spinner advances arc frames and holds the first with animations off (existing test, frame set updated); render budget stays within its bounds at the slower cadence.

**Verification.** No braille glyph in `src/`; spinner visibly turns.

---

### U3. Identity mark `›`

**Goal.** The diamond is gone from every surface.

**Requirements.** R3, D4

**Files.** `packages/tui/src/logo.ts`, `packages/tui/src/component/progress/format.ts`, `packages/tui/src/component/prompt/index.tsx`, `packages/tui/src/ui/dialog-prompt.tsx`, `packages/tui/src/ui/dialog-select.tsx`, `packages/tui/src/component/settings/page.tsx`, `packages/tui/src/component/plugin-route-missing.tsx`, `packages/tui/src/component/error-component.tsx`, `packages/tui/src/routes/session/index.tsx`, `packages/tui/src/feature-plugins/orchestration/index.tsx`, `packages/tui/src/feature-plugins/orchestration/panel.tsx`, `packages/tui/src/feature-plugins/orchestration/view.tsx`, plus the test files that assert the mark.

**Approach.** `mark = "›"`; `GLYPH.active`/`running` become `◐`; `PULSE = ["·","•","●","•"]`. Replace literal `◆` expectations in tests with the new glyphs (the tests that pass a pulse string keep working as-is).

**Test scenarios.** Prompt caret renders `›`; logo test asserts the new mark; the running-task glyph renders `◐`; live-line pulse frames come from the dot ramp; nothing in `src/` renders `◆`/`◇`/`◈`.

**Verification.** `grep -rn "◆" packages/tui/src` is empty; suites green.

---

### U4. Workflow definitions carry phases

**Goal.** The launcher can show what a workflow does before running it.

**Requirements.** R4, R8, D5

**Files.** `packages/schema/src/workflow.ts`, `packages/protocol/src/groups/orchestration.ts`, `packages/server/src/handlers/orchestration.ts`, `packages/core/src/workflow.ts`, `packages/client/src/promise/generated/*` (regenerated), `packages/core/test/workflow*.ts`

**Approach.** Add a `Phase` schema (`title`, optional `detail`) and `phases: optional(Schema.Array(Phase))` to `Definition`; the core's `definitions()` merges loaded phases the same way it merges a loaded description. Regenerate the client from `packages/client`.

**Test scenarios.** A project workflow with `meta.phases` lists its phases; a workflow with no phases omits the field; a broken script still lists (phases absent) rather than failing the list.

**Verification.** `bun run generate` produces no uncommitted drift; the endpoint returns phases for the built-in `ultra` workflow.

---

### U5. Cross-session run history endpoint

**Goal.** Recent runs are reachable without knowing their session.

**Requirements.** R7, R8, D6

**Files.** `packages/protocol/src/groups/orchestration.ts`, `packages/server/src/handlers/orchestration.ts`, `packages/client/src/promise/generated/*` (regenerated), `packages/core/test/workflow*.ts`

**Approach.** `GET /api/workflow` with optional `sessionID` and `limit` query params, delegating to the existing core list. Keep the per-session endpoint as-is.

**Test scenarios.** Omitting `sessionID` returns runs across sessions, newest first, capped by `limit`; passing `sessionID` matches the existing endpoint.

**Verification.** Server handler test covers both shapes.

---

### U6. Workflow launcher dialog

**Goal.** A Claude-Code-style picker: browse, understand, run.

**Requirements.** R4, R6, R7, D7

**Files.** `packages/tui/src/feature-plugins/orchestration/dialog-workflow.tsx` (new), `packages/tui/src/feature-plugins/orchestration/index.tsx`, `packages/tui/src/ui/dialog.tsx` (only if the host needs a new hook), tests: `test/feature-plugins/workflow-launcher.test.tsx` (new)

**Approach.** A searchable dialog with two sections: **Workflows** (name, description, source, phase chips, script path) and **Recent runs** (workflow, status, age, input, session). Enter on a definition prompts for input (pre-filled with the remembered value) and starts it; enter on a run opens its page. Actions: `s` save the selected dynamic run's script, `o` open the script in the editor. Reachable from the palette (replacing the current two-step prompt) and from the workflow page.

**Test scenarios.** Filtering by name/description narrows the list; a definition with phases shows them; running a workflow starts it with the typed input; a recent run opens its page; the remembered input pre-fills the prompt; an empty history renders an empty-state line rather than a blank dialog.

**Verification.** Palette → Workflow opens the launcher; a project workflow starts and its run appears in Recent.

---

### U7. Run navigator

**Goal.** A run reads like a task list you can walk.

**Requirements.** R5

**Files.** `packages/tui/src/feature-plugins/orchestration/view.tsx`, `packages/tui/src/feature-plugins/orchestration/panel.tsx`, `packages/tui/src/feature-plugins/orchestration/panel-model.ts`, tests: `test/feature-plugins/workflow-panel.test.tsx`, `test/feature-plugins/orchestration-view.test.tsx`

**Approach.** The page gains a step cursor: phases are headers, steps are rows with status glyph, attempt count and duration; the selected row shows a detail footer (state, task/agent, error or result excerpt) and `enter` opens that step's session; the header shows a progress summary (`4/9 steps · 2 running · Implement`). The panel keeps its compact form and reuses the same row model.

**Test scenarios.** A run with phases and steps renders headers plus rows in order; moving the cursor updates the detail footer; `enter` on a task step opens its session; a failed step shows its error in the footer; an empty run renders its phase list only.

**Verification.** `ctrl+x p` on a live run walks the steps and opens an agent session.

---

### U8. Save and reuse ergonomics

**Goal.** A dynamic run becomes a reusable named workflow without hunting for the right page.

**Requirements.** R6

**Files.** `packages/tui/src/feature-plugins/orchestration/index.tsx`, `packages/tui/src/feature-plugins/orchestration/view.tsx`, `packages/tui/src/util/persistence.ts` (or the storage context), tests: `test/feature-plugins/workflow-save.test.tsx` (new)

**Approach.** Extract the existing save flow into a shared function used by the page, the launcher and a new palette entry ("Save workflow script", enabled when the session has a dynamic run with a path). Remember the last input per workflow name in TUI storage and pre-fill the run prompt; add "Run again" to the navigator's actions.

**Test scenarios.** The palette entry is disabled without a dynamic run and saves with name+scope when one exists; the remembered input pre-fills the next run prompt for the same workflow; a scope choice writes to `.supercode/workflows` (project) or the global directory.

**Verification.** Saving from the palette then re-running from the launcher works end to end.

---

### U9. Docs and verification

**Goal.** The repo documents the new surfaces and the change is proven.

**Requirements.** R9

**Files.** `README.md`, `docs/workflows.md`, `docs/cheatsheet.md`, `docs/tui-interfaces.md`, `script/smoke/tui-smoke.sh`

**Approach.** Update the tab strip, spinner, mark and workflow surfaces in the docs; record the mark/tab decisions in the interface study; extend the smoke run with a launcher step (open the picker, see a built-in workflow, close) and a step for the new caret.

**Test expectation.** none for docs; the smoke run gains assertions.

**Verification.** Smoke passes; docs mention no removed glyph or vertical rail.

---

## Risks

- **Test churn from the mark.** ~89 literal `◆` assertions across the TUI suite; the replacement is mechanical but every failure has to be judged (identity vs state).
- **Strip restore vs. review fixes.** The review removed dead helpers and the rail; restoring the strip must not resurrect rail-only code (`sessionTabNeedsYou*`, the tooltip detail) — those stay deleted.
- **Protocol changes.** Adding `phases` and the global runs endpoint touches Schema/Protocol/Server/Core and the generated client; the client must be regenerated, not hand-edited.
- **Workflow dialog scope.** The launcher could grow into a workflow IDE; it stays a picker plus two actions.
- **Loading definitions for phases.** Listing now loads file-backed workflows; a broken script must degrade to "no phases", never fail the list.

## Verification

- `bun run check` at the root; `bun test` in `packages/tui`, `packages/cli`, `packages/plugin`, `packages/core`.
- `bun run generate` in `packages/client` leaves no drift.
- `bun run smoke` passes, including the new launcher and caret steps.
- Manual: strip motion, arc spinner, `›` caret, launcher run, navigator walk, save + re-run.
