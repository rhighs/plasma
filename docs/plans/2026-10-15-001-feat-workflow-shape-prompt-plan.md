---
title: Workflows On Demand — Ask for the Shape Plan
type: feat
status: active
date: 2026-10-15
---

# Workflows On Demand — Ask for the Shape Plan

## Summary

Stop planning dynamic workflows by default. Heavy work instead pauses once, early, and asks the user how to carry the job — a simple stateful pipeline, a pipeline with several agents per step, fully parallel agents, or a hybrid — in a purpose-built drawer that renders each candidate as a structure tree with its steps, agent counts, parallel width, review gates and rough cost. The agent derives the candidate shapes from the task itself and presents them; the user picks one, edits it, or declines and lets the work run inline.

The `ultracode` keyword stops meaning "plan a workflow for every task" and becomes the explicit "ask me about the shape" trigger. Workflows become opt-in per job instead of the default posture.

## Problem Frame

Today the choice is binary and made for the user: the `ultracode` keyword (or a title-level session flag) turns dynamic workflows on and every substantive task is planned into one, with the shape decided by the planner alone. The user sees the shape only after it exists — the workflow page and the run rows — and their lever is `p` pause, `r` retry, `x` stop, or reading the plan afterwards. There is no moment where the person says "for this job, three parallel agents per step with a review gate after each phase".

Meanwhile the workflow runtime already supports what those answers need: phases, steps, parallel fan-out (`max_parallel`), per-step agents, verification and review steps, and dynamic scripts. What is missing is the *choice*, and a surface for it.

## Requirements

- R1. Workflows are off by default. Nothing plans a workflow unless the user asked for one, directly or through the new prompt.
- R2. Heavy work triggers exactly one prompt, early, before the first step is planned — not after a plan exists and not repeatedly within a turn.
- R3. The prompt offers 2-4 candidate shapes derived from the task, covering at least: a simple stateful pipeline (one agent per step, sequential), a pipeline with multiple agents per step, and parallel agents (fan-out across independent work), plus a hybrid when the task has both independent and dependent parts.
- R4. Each candidate renders as a structure tree: phases and steps, the agent assigned to each step, parallel width where fan-out happens, the review/verify gates, and a rough cost (agent count and an order-of-magnitude token estimate).
- R5. The user can pick one, edit it (add or remove a step, set the parallel width, toggle a gate), or decline — declining runs the job inline in this session.
- R6. The chosen shape is what actually runs: the workflow starts from that tree, not from a planner's independent decision.
- R7. The choice is remembered for the session (so a second heavy task does not re-ask) with an obvious way to un-remember.
- R8. `ultracode` keeps a meaning: it asks for the shape prompt for this turn instead of silently planning. There is a way to ask for the prompt explicitly even when the task does not look heavy.
- R9. The drawer is a first-class surface: keyboard-driven, readable at 80 columns, honest about what it cannot show (no invented estimates), and it does not block a non-workflow path.

## Scope Boundaries

**In scope:** the default-off posture, the heavy-work trigger, the shape candidate model, the drawer, the session-level memory, and starting the run from the chosen shape.

**Deferred to Follow-Up Work:** editing a shape mid-run, reusable shape presets saved as workflows, and per-project shape defaults.

**Outside this product's identity:** a general workflow IDE.

## Key Technical Decisions

**D1. The trigger is a heuristic with an escape hatch.** "Heavy" is decided from the task's shape (files it touches, whether it decomposes into independent parts, whether it needs verification), not from a token estimate. The agent may always ask explicitly, and the user may always decline; a decline that becomes recurring is the signal to tune the heuristic, so it is logged as a property of the turn.

**D2. Shapes are data, not prose.** A shape is a tree: ordered phases, each with steps; a step names an agent role, an optional parallel width, and optional gates (verify, review). The drawer renders the tree; the run is built from it. This keeps the choice and the execution the same object, which also makes "what did I choose" answerable later.

**D3. The drawer is a sibling of the question dialog, not a reuse of it.** The existing question tool is built for a short answer with options; a shape needs structure, navigation and editing. Share the host and the styling vocabulary, not the schema. (Check `packages/tui/src/ui/` for the question dialog and its drawer host, and follow whichever pattern the newest dialogs use.)

**D4. Declining is a first-class answer.** "Run it inline" must be as reachable as the shapes, and it must not leave a half-created workflow row behind.

**D5. The prompt happens once per heavy job, before planning.** The runner asks on the first step boundary where the task's shape is knowable, then plans against the answer. Re-asking inside the same turn is a bug.

## Implementation Units

### U1. Default-off posture and the trigger

**Goal.** Nothing plans a workflow unless asked; heavy work produces exactly one prompt.

**Requirements.** R1, R2, R8

**Files.** `packages/core/src/workflow.ts` (the plan/start path), `packages/core/src/workflow/ultra.ts` (the built-in planner and its objective check), `packages/tui/src/feature-plugins/orchestration/index.tsx` (the `ultracode.toggle` command and session flag), `packages/tui/src/config/index.tsx` (any `experimental` workflow flag), plus the prompt-side surface for the keyword.

**Approach.** Remove the implicit plan-on-every-task path; make the trigger explicit (keyword or an agent decision) and gate it behind the ask. Keep the run machinery untouched.

**Test scenarios.** A substantive task with workflows off plans nothing and runs inline; a task that looks heavy produces exactly one ask; declining produces no workflow rows; `ultracode` produces the ask rather than a run.

### U2. Shape model

**Goal.** A shape is data the drawer can render and the runtime can run.

**Requirements.** R3, R4, R6

**Files.** `packages/schema/src/workflow.ts` (a shape struct beside `Definition`/`Run`), the planner that derives candidates, `packages/core/src/workflow.ts` (start from a shape).

**Approach.** Define the tree (phases → steps → {role, parallel width, gates}) and the mapping from a shape to a dynamic script or a direct run. The planner proposes candidates; the schema keeps them serializable so a choice can be recorded.

**Test scenarios.** A task with independent parts yields a parallel candidate; a task with one dependent chain yields a sequential candidate; a chosen shape starts a run whose steps match the tree; an empty or nonsensical shape is rejected before it starts.

### U3. The shape drawer

**Goal.** A drawer that shows the trees and takes a decision.

**Requirements.** R4, R5, R9

**Files.** `packages/tui/src/ui/` (the new drawer beside the question dialog), `packages/tui/src/feature-plugins/orchestration/` (opening it from the run path), the agent tool that raises it.

**Approach.** Keyboard navigation over candidates, the selected candidate's tree rendered with steps, agents, parallel widths and gates, an edit affordance for step add/remove, parallel width and gate toggles, and two explicit actions: run this shape, run inline. The tool that asks is the agent's — the drawer is how it is answered.

**Test scenarios.** The drawer renders 2-4 candidates with their trees at 80 and 120 columns; navigation changes the preview; editing a width changes the tree shown; choosing a shape returns it to the caller; declining returns the inline decision; an empty candidate list cannot render.

### U4. Remember and un-remember

**Goal.** One ask per job, not per step.

**Requirements.** R7

**Files.** the session storage path used by other session-level choices, plus the drawer's footer action.

**Approach.** Record the answer for the session; offer "stop asking" and a way to clear it in the same surface the choice was made.

**Test scenarios.** A second heavy task in the session does not ask; clearing the memory makes it ask again.

### U5. Docs and verification

**Goal.** The change is documented and proven.

**Requirements.** All.

**Files.** `docs/workflows.md`, `README.md`, `docs/tui-interfaces.md`, plus tests across core and the TUI.

**Approach.** Document the default-off posture, the prompt and how to answer it; record the drawer in the interface study. Verify with the package suites and the tmux smoke run; extend the smoke run with a step that answers the drawer.

## Risks

- **The heuristic becomes the feature.** If "heavy" is wrong often, the prompt is noise; the escape hatch and the session memory are the mitigations, and the declined-versus-asked ratio is the measurement.
- **A shape that cannot run.** The drawer must only offer shapes the runtime can express; the mapping from shape to run is the contract to test first.
- **Cost estimates that lie.** An order-of-magnitude token estimate is useful only if it is derived from something real (agent count × expected step size). If it cannot be, show the agent count and say the rest is unknown.
- **The prompt interrupts flow.** It must arrive once, early, and be answerable in one keystroke.

## Verification

- `bun run check` at the root; `bun test` in `packages/core`, `packages/tui`, `packages/cli`, `packages/plugin`, `packages/server`.
- `bun run generate` in `packages/client` leaves no drift after the schema change.
- `bun run smoke` passes, including a new step that answers the shape drawer.
- Manual: a heavy task asks once; the chosen tree is what runs; declining runs inline; a second heavy task in the session does not ask.
