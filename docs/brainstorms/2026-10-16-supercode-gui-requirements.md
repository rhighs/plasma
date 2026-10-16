---
date: 2026-10-16
topic: supercode-gui
status: proposed
---

# Supercode GUI — Monocode Fork

## Summary

Build a desktop workspace for Supercode by adapting Monocode into the Supercode monorepo, with Supercode as its only first-class agent runtime and the `claude` and `codex` CLI adapters retained as secondary harnesses. The workspace carries projects, session tabs and splits, an integrated editor, terminal, diffs and git/worktrees, drives real sessions with live activity, approvals and honest reconnect, and manages tool and context servers. Web and mobile stay control surfaces over the same execution state, and v1 proves each slice of the mesh end to end at proof depth rather than productizing any single slice.

---

## Problem Frame

Supercode ships one interface on purpose: a TUI backed by a local server and the core runtime, with the desktop and web apps removed upstream (see `docs/upstream.md` and `AGENTS.md`). Everything an operator does around an agent session therefore happens in the terminal: watching activity, answering approvals, editing alongside the agent, and inspecting changes. Tools are configured through files and CLI commands, and the remote work in flight in this repository is a control plane for web and mobile machines, not a desktop workspace.

The runtime substrate for a richer client already exists: durable per-session message history with cursors, a durable event log with replay watermarks, structured turn diffs, server-owned pending approvals, idempotent prompt admission, and a generated browser-clean typed client (`packages/core`, `packages/protocol`, `packages/client`; see `docs/plans/2026-10-13-002-feat-remote-control-plan.md`). The remote client packages (`packages/remote`, `packages/remote-client`, `packages/remote-ui`, `packages/remote-app`) landed 2026-10-15 as the first consumer of that substrate.

The team has tried Monocode's desktop workspace — project navigation, session tabs and splits, editor, terminal and diffs in one window — and liked the shape. The cost of the current arrangement is the split itself: supervising sessions, editing, and managing tooling each pull the operator to a different surface, while the desktop — where sustained work happens — has no client at all.

```mermaid
flowchart TB
  GUI["Desktop GUI<br/>(Monocode fork)"] --> CLIENT["Typed client"]
  TUI["TUI"] --> CLIENT
  EXPO["Web + mobile<br/>(remote packages)"] --> CLIENT
  CLIENT --> SERVER["Supercode server<br/>session authority"]
  SERVER --> CORE["Core runtime:<br/>sessions, approvals,<br/>workflows, diffs"]
  CORE --> TOOLS["MCP servers<br/>(tools)"]
  CORE --> CTX["Context servers<br/>(CSP)"]
```

---

## Actors

- A1. **Operator at the desktop** — the person doing sustained work: driving sessions, editing, answering approvals, managing tools and context.
- A2. **Operator on web or mobile** — the same person away from the machine: watching, steering, answering, reading diffs.
- A3. **Supercode runtime** (server and core) — owns session, approval and task state and execution; the single authority every client renders.
- A4. **Tool servers (MCP)** — provide tools to sessions; run on a named machine under a global or project scope.
- A5. **Context servers (CSP)** — installed and scoped like tools; propose context at the model-request boundary while the host owns selection, budget and receipts.

---

## Key Flows

- F1. **Run a session end to end (desktop)**
  - **Trigger:** the operator opens a project and starts a session.
  - **Actors:** A1, A3
  - **Steps:** open the project → start a session → watch live activity alongside files and terminal → answer an approval or input request → let the agent edit → read the stacked diff → stop or let it complete.
  - **Outcome:** the work happened in one window, with the server as the only executor.
  - **Covered by:** R5, R6, R7, R8, R9, R17

- F2. **Reconnect after a disconnect**
  - **Trigger:** the GUI, the connection or the server restarts mid-session.
  - **Actors:** A1, A3
  - **Steps:** the GUI shows a truthful disconnected state → the operator reconnects → state is rebuilt from the server's durable projections → pending approvals are re-fetched → work continues without duplication.
  - **Outcome:** nothing executed twice, nothing silently queued, nothing lost silently.
  - **Covered by:** R6, R10, R11

- F3. **Manage a tool server**
  - **Trigger:** the operator needs a new MCP server or must fix one.
  - **Actors:** A1, A3, A4
  - **Steps:** add a local or remote server → authenticate if needed → choose scope → enable/disable → inspect connection state, errors and logs.
  - **Outcome:** the operator can see which machine runs the server, its scope and which sessions can use it.
  - **Covered by:** R12, R13

- F4. **Add and inspect a context server**
  - **Trigger:** the operator wants a context provider wired into sessions.
  - **Actors:** A1, A3, A5
  - **Steps:** install a server through the context-servers surface → enable it at a scope → run a session → open the inspector for a request → read provenance, omissions and budget.
  - **Outcome:** context selection is explainable at the point it happened.
  - **Covered by:** R14, R15

- F5. **Control from web or mobile**
  - **Trigger:** the operator is away from the desktop.
  - **Actors:** A2, A3
  - **Steps:** pair or sign in → open a session → watch activity → steer → answer an approval → read a diff.
  - **Outcome:** the same execution state is visible and controllable from the smaller client.
  - **Covered by:** R18

---

## Requirements

**Fork, provenance and maintenance**

- R1. Monocode is imported as a dedicated workspace package (candidate name `packages/gui`), pinned to a recorded upstream commit, with its MIT license and attribution notices preserved and a provenance record for the imported subtree.
- R2. The package builds and runs inside the repository's tooling without changing the monorepo's package manager, and its JS/TS follows the repository's lint, format and typecheck conventions wherever the fork's own build does not force otherwise.
- R3. The preserve-set is pinned before adaptation begins: project navigation, session tabs and splits, integrated editor, terminal, diffs, git/worktrees. Monocode features outside the preserve-set are not carried.
- R4. Divergence from Monocode upstream is recorded in a ledger — what changed and why — so a future sync remains possible; the sync cadence itself is undecided.

**Agent surface and session ownership**

- R5. Supercode is the only first-class agent runtime: sessions, providers and models come from Supercode's own surfaces. The `claude` and `codex` CLI harness adapters are retained as secondary providers; the other Monocode providers are removed.
- R6. The Supercode server is the single authority for session, approval and task state. The GUI renders state and issues commands; it never executes or owns a session, and reconnection cannot duplicate or lose execution.
- R7. Live session activity is visible while work runs — assistant output, tool calls and results, subagent and workflow rows, status transitions — and running work can be stopped and resumed where the runtime supports it.
- R8. Pending approvals and input requests appear in the GUI and are answerable there; answers apply to the same session, and the GUI never widens the local permission policy.
- R9. When the connection is lost, the GUI says so: status is visible, sending follows the settled reconnect vocabulary, and returning to a session rebuilds state from the server's durable projections instead of assuming continuity.
- R10. After a server or GUI restart, pending approvals and running state are re-fetched, not cached; a request that no longer exists is dismissed without a blocking error loop.

**Tools and context servers**

- R11. MCP servers are managed from the GUI over the runtime's existing capability: add and remove local and remote servers, authenticate, enable and disable, and inspect connection state, errors and logs.
- R12. Server management makes scope and ownership explicit: which machine runs each server, whether it is global or project-scoped, and which sessions can use it.
- R13. Context servers (CSP) can be installed, configured, scoped, enabled and disabled through the same style of surface, following the protocol rather than inventing GUI-only semantics.
- R14. The context inspector shows, per request, which items were selected with their provenance, what was omitted or rejected and why, and budget and accounting as the host reports it.

**Diff presentation**

- R15. Diff views present changed files as one scrollable sequence — file sections stacked and collapsible, with per-file and total change counts — rather than one file at a time.

**Clients and remote**

- R16. Web and mobile remain control surfaces on the remote client path — pair, watch activity, steer, answer approvals and input requests, read diffs — rendering the same execution state as the desktop.
- R17. Full editing, terminal and worktree operations stay desktop-only in v1; the remote path does not attempt parity.

**Policy**

- R18. The repository's TUI-first policy statement is amended to admit the desktop GUI as a supported client, with the TUI remaining the reference interface.

---

## Acceptance Examples

- AE1. **Covers R6, R9, R10.** Given a session is running with a pending approval and the GUI closes, when the GUI reopens and reconnects, the session shows its current activity, the pending approval is still answerable, and no step re-executes.
- AE2. **Covers R9.** Given the server is unreachable, when the operator types a prompt, the text is retained and sending is disabled with a visible disconnected state — nothing is silently queued.
- AE3. **Covers R11, R12.** Given one MCP server is configured globally on the connected machine and another is project-scoped elsewhere, when the tools surface lists them, each entry names its scope and the machine that runs it.
- AE4. **Covers R13, R14.** Given a sample context provider is installed through the context-servers surface, when a session runs, the inspector shows that provider's items with revision and source, what was omitted, and the budget accounting the host reports.

---

## Success Criteria

- A full day of agent work happens in the GUI with the TUI unopened: sessions driven, approvals answered, edits made, tools and context managed — and the operator chooses it again the next day.
- A session survives a GUI restart or a disconnect with no duplicated execution and no silently lost approval.
- The web and mobile control flow (pair, watch, steer, answer, read diff) works against the same execution state as the desktop.
- A context server can be added through the UI and its contribution explained in the inspector, with no bundled provider required.
- Planning the import does not have to invent product behavior, the preserve-set, the agent-surface boundary or the deferred set — all are stated here.

---

## Scope Boundaries

- **DRP is dropped** from the product direction, not deferred; no demand/task protocol seams are built.
- **Looksee and review integration is deferred**: no review threads, verdicts, draft reviews or comparison scopes in v1. Looksee stays a separate product for now.
- **No bundled context provider** and no CSP conformance claim in v1; a fixture or sample provider proves the path through the same install surface.
- **Monocode extras are not carried**: Monos, inbox (GitHub/Jira/Linear/Azure DevOps), notes, orchestration, quick composer, `/operator`, usage chips.
- **Monocode's SSH remote-access host is not carried**; the repository's remote packages remain the single transport and ownership path for remote access.
- **Nine of Monocode's eleven CLI providers are removed** (`claude` and `codex` retained).
- **Upstream sync cadence is undecided**; only the divergence ledger is committed.
- **Full editing parity on web and mobile** is not attempted.

---

## Key Decisions

- **Fork into the monorepo rather than a separate repository or a greenfield build**: one protocol and client surface, atomic changes across GUI and runtime, and the fork's workspace experience reused instead of re-invented.
- **Supercode-only agent surface, with `claude` and `codex` retained**: provider breadth is traded for a seam that survives upstream movement, while the two most-used external harnesses stay available.
- **All slices in v1, each at proof depth**: import, sessions end to end, tool and context management, and the remote control subset — DRP and review were cut along the way rather than deferred in name only.
- **CSP is interface-first**: management surface plus inspector, fixture-proven, no bundled provider.
- **Web and mobile are control surfaces** on the existing remote path over the same execution state; no second execution owner is introduced.
- **The preserve-set is pinned explicitly** because Monocode was tried, not lived in: the seven foundation items, with the extras left behind.
- **Approvals are server-owned pending state**: clients render and re-fetch them; this is existing runtime behavior the GUI must adopt, not invent.

---

## Dependencies / Assumptions

- The runtime substrate the GUI needs already exists and is used by the remote clients: durable message history with cursors, an event log with replay watermarks, turn diffs, idempotent prompt admission, server-owned approvals, and a generated typed client (`packages/protocol`, `packages/client`, `packages/core`).
- **Approval surfaces only have content when something asks.** In this fork an `ask` is produced via a plugin `permission.evaluate` hook, so the v1 demonstration needs such a plugin.
- The repository's policy documents (`AGENTS.md`, `docs/upstream.md`) currently state the TUI-first posture and that desktop/web were removed on purpose; the import lands with the policy amendment and is otherwise read as a violation.
- Monocode is MIT-licensed and remains available upstream; its exact imported commit is recorded at import time.
- The existing remote plan (`docs/plans/2026-10-13-002-feat-remote-control-plan.md`) keeps web and mobile in the control-plane shape; this document does not change that plan.
- CSP's supported path today is local stdio servers, and receipts are best-effort on the wire, so the inspector must read host-local dispatch results.

---

## Outstanding Questions

### Resolve Before Planning

- [Affects R4][User decision] Upstream sync cadence was deferred during brainstorming. Working assumption: narrow divergence plus periodic merges; confirm the cadence or a revisit point around the import.

### Deferred to Planning

- [Affects R1][Technical] How the Tauri/Cargo app and its npm lockfile coexist with the monorepo's Bun workspace conventions, and whether the package splits into JS and native parts.
- [Affects R5][Technical] Which parts of Monocode's Rust-side provider handling must be removed versus kept for the `claude` and `codex` adapters, and where the Supercode-backed harness entry plugs into the retained adapter seam.
- [Affects R6, R9][Technical] Mapping Supercode's event stream, durable projections and reconnect vocabulary onto the GUI's session, activity and approval surfaces; reuse `packages/remote-client` and `packages/client` connection semantics rather than inventing a second model.
- [Affects R8, R10][Technical] Which plugin provides the `permission.evaluate` ask for the v1 demonstration, and how multi-client approval resolution is surfaced when two clients answer.
- [Affects R11, R12][Technical] Which machine attribution is available for MCP servers under remote project configs, and how the MCP panel reuses the existing `mcp.*` endpoints and scope model.
- [Affects R13, R14][Technical] The CSP revision to pin, the host embedding path, and the conformance gaps in its 0.1 draft.
- [Affects R15][Technical] Whether Monocode's diff surfaces already support stacked multi-file presentation or need new UI.
- [Affects R16][Needs research] Which remote control flows already exist in `packages/remote-ui` and `packages/remote-app` versus need building for the control subset.
