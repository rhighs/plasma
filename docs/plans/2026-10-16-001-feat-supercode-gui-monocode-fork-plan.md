---
title: Supercode GUI — Monocode Fork Into the Monorepo
type: feat
status: active
date: 2026-10-16
origin: docs/brainstorms/2026-10-16-supercode-gui-requirements.md
---

# Supercode GUI — Monocode Fork Into the Monorepo

**Target repo:** this repository (`supercode`). Paths prefixed `monocode:` are relative to the Monocode upstream repository, which is not vendored here; all other paths are relative to this repository.

## Status (2026-10-16, first landing on `gui-monocode-import`)

| Unit | State |
|---|---|
| U1 — import and land the fork | **Landed.** Upstream tree at `3e37ad3c0`; provenance and divergence ledger in `packages/gui/UPSTREAM.md`; repo gates wired (oxlint, Biome, turbo typecheck, the package's Vitest script); policy documents amended. The web build and the debug desktop binary both build. |
| U2 — trim to the preserve-set | **Partly landed, deliberately.** The nine non-retained providers are gone (registry closed over `supercode`/`claude`/`codex`), `host/**` is gone apart from the one Windows ACL script the restored SSH code compiles against, and Monocode's remote-access documentation is gone. The SSH remote *client* feature is retained and its Rust side restored, so the retained surface is coherent rather than a dead path. The extras — Monos, inbox, notes, orchestration, quick composer, `/operator`, usage chips — are **deferred**: removing them is a refactor of a 13.5k-line `App.tsx`, three automated attempts failed on it, and it has to be done one feature at a time with the compiler as the guide. |
| U3 — Supercode harness entry | **Landed.** Adapter, transport, catalog and endpoint resolution behind the retained `HarnessAdapter` contract; server-owned turns, approvals and control; runtime provider/model catalog; side-question text prompts (`runTextPrompt`); native service discovery (`supercode_service_endpoint`); adapter unit tests; `scripts/probe-supercode-server.ts` proves connect → catalog → create a session → visible → cleanup against a live server. |
| U4 — session, activity and approval surfaces | **Deferred.** The upstream surfaces drive the adapter; none of it has been verified in a running app. |
| U5 — reconnect and resync | **Deferred.** The transport carries connection status and detach semantics; the durable-projection resync model is not implemented. |
| U6 — stacked multi-file diffs | **Deferred** (the stacked presentation of changed files). |
| U7 — MCP management panel | **Deferred.** The server's `mcp.*` surface is reachable and probed (servers, scope, status); the fork's own MCP UI still points at Monocode's configuration. |
| U8 — context servers (CSP) and the inspector | **Deferred.** |
| U9 — remote control subset | **Deferred**, and partly covered by the remote-clients work already on `main`. |
| U10 — acceptance | **Partly.** Gate runs, both builds and the transport probe are recorded in `packages/gui/UPSTREAM.md`; interactive drills need a running desktop app and a person driving it. |


## Summary

Import Monocode into this monorepo as `packages/gui`, trim it to the pinned preserve-set, and replace its agent surface with one that talks to the Supercode server through `@supercode/client` — so the desktop workspace drives real Supercode sessions with live activity, approvals and honest reconnect. Tool and context management land as panels over existing runtime capability, the diff view gains stacked multi-file presentation, and the web/mobile control subset is extended on the remote clients that already consume the same state. The plan sequences this as five phases over ten units, landing each behind the repository's existing gates.

---

## Problem Frame

The runtime substrate a desktop client needs already exists and is consumed only by the remote clients: durable per-session message history with cursors, a durable event log with replay watermarks, turn diffs, idempotent prompt admission, server-owned pending approvals, and a generated typed client (`packages/protocol`, `packages/client`, `packages/core`). What does not exist is a desktop client, and Monocode's workspace shape — which the team tried and liked — lives outside the repository as a single-package npm repo with its own server, its own providers and its own remote protocol. The work is therefore an import with a heart transplant: keep the workspace, replace the agent surface, and delete what the preserved shape does not need.

The origin document ([docs/brainstorms/2026-10-16-supercode-gui-requirements.md](../brainstorms/2026-10-16-supercode-gui-requirements.md)) fixes the product boundaries this plan must not re-open: Supercode-only agent surface with `claude` and `codex` retained, DRP dropped, Looksee/review deferred, CSP interface-first with no bundled provider, and web/mobile as control surfaces.

---

## Requirements

- R1. (origin R1, R2, R4, R18) Monocode lands as `packages/gui` under the repository's gates, with provenance, license and divergence records, and the policy documents amended rather than left contradicted.
- R2. (origin R3) The package is trimmed to the preserve-set: projects, session tabs and splits, editor, terminal, diffs, git/worktrees; nine CLI providers, the SSH remote host and the extras are removed.
- R3. (origin R5, R6) Supercode is the only first-class agent runtime in the GUI; the server is the single authority for session, approval and task state.
- R4. (origin R7, R8, R9) Live activity, approvals and input requests are visible and answerable in the GUI; running work can be stopped and resumed where supported.
- R5. (origin R9, R10) Reconnect is honest and resyncs from durable projections; approvals are re-fetched, never cached; nothing is silently queued or executed twice.
- R6. (origin R15) Diff views stack changed files in one scrollable sequence with per-file and total counts.
- R7. (origin R11, R12) MCP servers are managed from the GUI over existing runtime capability, with scope and machine made explicit.
- R8. (origin R13, R14) Context servers are installed and managed through the GUI, and the context inspector explains selection, omissions and budget from host-local results.
- R9. (origin R16, R17) The web/mobile control subset works over the same execution state as the desktop; editing parity is not attempted.
- R10. (origin summary, success criteria) The v1 acceptance pass proves the mesh end to end at proof depth — a day-in-the-life desktop run, a reconnect drill, an MCP drill, a CSP drill and a remote drill.

**Origin actors:** A1 (operator at the desktop), A2 (operator on web/mobile), A3 (Supercode runtime), A4 (tool servers), A5 (context servers)

**Origin flows:** F1 (run a session end to end), F2 (reconnect after a disconnect), F3 (manage a tool server), F4 (add and inspect a context server), F5 (control from web or mobile)

**Origin acceptance examples:** AE1 (reconnect keeps a pending approval answerable, no re-execution), AE2 (unreachable server is visible, nothing silently queued), AE3 (servers list scope and machine), AE4 (inspector shows provenance, omissions and budget)

---

## Scope Boundaries

- No second session owner: the GUI never executes agent work, and no Monocode host/session engine survives the trim.
- No DRP, no review loop, no bundled context provider, no provider breadth beyond `claude` and `codex` (carried from origin).
- Monocode's extras — Monos, inbox, notes, orchestration, quick composer, `/operator`, usage chips — are not carried (carried from origin).
- No upstream sync cadence is committed; only the divergence ledger and the recorded upstream commit (origin outstanding question, see Open Questions).
- No new server/protocol surface unless a panel cannot be built over what exists; any protocol change regenerates the client (`bun run generate` in `packages/client`) rather than hand-editing generated files.
- The TUI remains the reference client and must keep working unchanged.

### Deferred to Follow-Up Work

- Certificate signing and notarisation for desktop releases: separate release work; v1 acceptance runs a local build.
- Native device verification of the mobile control subset: this environment cannot run simulators or devices; web build plus code-level checks are the v1 bar, device verification happens on hardware.
- Looksee integration and the review loop: deferred in origin; if revived, the stacked diff presentation this plan lands is the surface it would attach to.
- Upstream Monocode sync execution: the ledger and pinned commit land now; the first sync exercise is separate work.

---

## Context & Research

### Relevant Code and Patterns

- Generated client and boundaries: `packages/client` (zero-Effect promise client at the root; `./effect` rich client; `./solid` state store and connection; `./service` Node-bound service-registration discovery), `packages/client/test/import-boundaries.test.ts`; clients talk to the server only through `@supercode/client` (`AGENTS.md`, `docs/architecture.md`).
- Client package shape to copy: `packages/remote-client`, `packages/remote-ui`, `packages/remote-app` (added 2026-10-15) — `@supercode/<name>`, `private: true`, `type: module`, exports mapping to `./src/*.ts`, `test`/`typecheck` scripts, tests under `test/`.
- Reconnect precedent and vocabulary: `packages/remote-client/src/connection.ts` (platform-neutral) and `packages/client/src/solid/connection.ts` (statuses, idle/keepalive timings, bounded history); resync vocabulary `anchor_unavailable | queue_overflow | machine_restarted`, `replay.window`, single cursor translation `cursorAfter` in `packages/remote/src/relay.ts`.
- Ownership semantics: server-owned pending approvals in `packages/core/src/permission.ts`; durable message projection and event log in `packages/core/src/session/store.ts`, `packages/schema/src/event-log.ts`; prompt admission with idempotent inbox ids in `packages/schema/src/session-inbox.ts`.
- MCP surface: `packages/protocol/src/groups/mcp.ts` (`mcp.list`, `mcp.add`, `mcp.remove`, `mcp.connect`, `mcp.disconnect`, `mcp.resource.catalog`; three under `/api/experimental/...`), config ownership in `packages/schema/config/mcp.ts`, CLI `supercode mcp add|auth`, settings surface precedent in `docs/settings.md`.
- Policy text to amend: `AGENTS.md` (line 1: desktop/web "removed on purpose; do not reintroduce them"; also "current implementation changes belong in packages/…" list), `docs/upstream.md` (removed-surfaces table), `README.md` ("lean fork … desktop and web apps … removed").
- Prior-art plan for the remote side: `docs/plans/2026-10-13-002-feat-remote-control-plan.md` (ownership, resync and multi-client notes; R11 keeps desktop-native out of *that* plan's release) and `docs/plans/2026-10-15-003-remote-control-client-handoff.md` (what is built, what remains, environment limits).
- Provenance precedent: `packages/core/src/github-copilot/README.md` and `packages/core/src/database/drizzle/README.md` carry a `## Provenance` section naming upstream sources and update guidance.
- Server discovery and client entry points: the registration file at `~/.local/state/supercode/service-<channel>.json` (URL, PID, password; mode 0600) or an explicit `--server` plus `SUPERCODE_PASSWORD`; `packages/client` exports `.` (zero-Effect promise client), `./effect`, `./solid` (state store and connection) and `./service` (service-registration discovery).
- Durable replay for clients: the volatile `GET /api/event` stream plus the durable `GET /api/experimental/session/:id/log` replay (`after`/`follow`).
- Remote relay reality today: `packages/remote/src/relay.ts` serves seven methods (`session.list/get/active/interrupt/prompt/messages`, `project.list`) while `packages/control/src/methods.ts` allowlists seventeen; approvals, diffs and `session.create` return `unsupported` by design, and `packages/remote-ui` has no approvals screen and no live message streaming yet.
- MCP state readable by a client: `mcp.list` (name, status, integrationID, scope) and ephemeral `mcp.status.changed` events; status is a tagged union (`connected | pending | disabled | failed | needs_auth`). There is no log endpoint — server logs are files under `~/.local/share/supercode/log/`.
- Repo gates and formatting: `bun run check` (oxlint + Biome over `plugins/**` + turbo `tsgo` typecheck), `bun turbo test`, and a generated-client check in CI; Prettier settings `{ semi: false, printWidth: 120 }`; `tsgo` only — `AGENTS.md` forbids running `tsc` directly. No Rust or Cargo precedent exists anywhere in the tree.
- New-package convention: an import-boundary test asserting the package never imports `core` or `server` (`packages/remote-client/test/import-boundaries.test.ts`).
- Monocode seams to keep: `monocode:src/integrations/harness/core/registry.ts` + `register.ts` + `types.ts` (the adapter contract), `monocode:src/integrations/harness/providers/opencode/` (the HTTP+SSE service adapter closest to a Supercode harness entry), `monocode:src/features/source-control/ui/` (`UnifiedDiffView.tsx`, `WorkingTreeDiff.tsx`, `SessionChangesDiff.tsx`, `CommitDiff.tsx`), `monocode:src/features/workspace/ui/` (tabs and panes).
- Monocode pieces to delete: `monocode:src/integrations/harness/providers/{antigravity,cursor,devin,fx,grok,hermes,omp,pi}` plus per-provider Rust modules (`monocode:src-tauri/src/{cursor_store.rs,devin_config.rs,pi_usage.rs,codex_mono_store.rs}` as identified at import), `monocode:host/`, `monocode:docs/remote-access.md`, `monocode:src-tauri/src/remote*.rs` and bootstrap scripts.

### Institutional Learnings

- New client packages have a fixed shape and a working precedent one day old (`packages/remote-app`, `packages/remote-ui`); follow it rather than inventing conventions.
- `GET /api/event` is volatile (drop-queue of 4096 that fails the stream on overflow) and payload persistence is off by default, so reconnection rebuilds from the durable `session_message` projection plus re-fetched `session.active`, `inbox.list` and `permission.list`. `Event.Seq` is a gap detector only and must never be compared with `session_message.seq`.
- Approvals are server-owned, in-memory pending state that never expires; a server restart makes the model re-ask. There is no presence or ownership between clients yet: two clients answering is first-reply-wins with no loser signal — do not add a second lock.
- In this fork an approval `ask` is only produced by a plugin `permission.evaluate` hook, so the acceptance demonstration needs one.
- MCP incidents to respect: show state and scope and allow restart, retry timed-out cold starts, bound concurrent starts. Global servers are shared once per process; project servers are per location; Claude-imported servers are read-only.
- UI rules from the clients run: offline, empty, reconnecting, failed, revoked and waiting must never merge into one state; a missed connection is never shown as worker failure.
- Hazard register: pending form lost after reconnect (fixed by dismissing rejected prompts locally and resending on reconnect); stale prompt loops; unfollowed sessions must not have their events merged into the followed view.
- Environment hazard: Bun cannot parse React Native Flow source pulled in via a barrel; use import subpaths the way the remote clients do.
- No `docs/solutions/` directory exists in this repo; learnings live in plan/handoff docs and provenance READMEs.

### External References

- Monocode upstream: `github.com/hardbeat920/monocode` (MIT, Copyright (c) 2026 Nick; NOTICE disclaims provider trademarks). Pin the exact commit in `packages/gui/UPSTREAM.md`.
- Tauri 2 desktop shell (build, sidecar, bundling) — upstream's own build scripts are the reference; no new external research needed.
- CSP 0.1 draft (`github.com/superaligned-to/context-server-protocol`) — pin the revision; treat as experimental.

---

## Key Technical Decisions

- **Import method: snapshot with a recorded commit and a divergence ledger.** Re-importing the upstream tree through a subtree-style pull is the future sync mechanism; the ledger records every deviation so a sync can reason about conflicts. Chosen over a submodule (no submodule precedent in this repo) and over vendoring history (noise for a single-package upstream).
- **The agent surface is a harness entry, not a rewrite.** Supercode plugs into Monocode's retained `HarnessAdapter` contract as one more provider (modeled on the existing `opencode` HTTP+SSE service adapter), so the UI keeps driving a provider abstraction while everything behind it is Supercode. Chosen over replacing the harness layer wholesale because it keeps the UI diff small and the seam testable.
- **`packages/gui` keeps Vitest.** The upstream suite is large and co-located; the package's `test` script runs Vitest so the repo's `bun turbo test` reaches it, and this deviation is recorded in the ledger. Typecheck runs through `tsgo` per the repository rule (never `tsc` directly), and upstream's `tsc && vite build` build script splits into `vite build` plus the package's `typecheck` script.
- **Reconnect adopts the settled vocabulary and the durable-projection rebuild.** The GUI reuses the connection state machine and status semantics of `packages/remote-client/src/connection.ts` and the resync vocabulary already in the repo — no second cursor format, no second reconnect model.
- **Approvals are rendered, never cached.** Pending requests are re-fetched on attach and after any reconnect; a request that has disappeared is dismissed locally without a blocking error.
- **MCP and context management are panels over existing capability.** MCP uses the existing `mcp.*` endpoints and the global/project scope model. CSP gets a host integration in the runtime plus a management surface; the inspector reads host-local dispatch results because wire receipts are best-effort.
- **CSP v1 is local stdio only**, matching the protocol's supported path, with no bundled provider — a sample provider proves install → selection → receipt.
- **One stacked diff renderer** serves session-changes, working-tree and commit diff surfaces rather than three divergent views.

---

## Open Questions

### Resolved During Planning

- Import method: snapshot plus recorded commit; subtree-style re-import for future syncs (see Key Technical Decisions).
- Test runner inside `packages/gui`: Vitest retained, wired into the repo's turbo test pipeline, deviation recorded.
- Which Monocode providers stay: `claude` and `codex` only, with the `opencode` adapter's transport shape as the template for the Supercode entry.
- Where the divergence ledger lives: `packages/gui/UPSTREAM.md`, pointed to from `docs/upstream.md`.

### Deferred to Implementation

- How much of the React/Vite tree typechecks cleanly under `tsgo` (running `tsc` directly is forbidden): discoverable on first run; the gate must be green and the build script must stop bundling typecheck into the build.
- The exact set of Rust-side modules to delete versus keep for `claude` and `codex`: discoverable by building after the provider delete; `cargo clippy`/`cargo test` are the arbiters.
- Which plugin supplies the `permission.evaluate` ask for the acceptance run: choose the smallest existing plugin or a fixture during U4.
- Whether Monocode's diff surfaces already stack multiple files or need new UI: audit during U6; the requirement is the presentation, not a particular component.
- Which of the remote control flows already work end to end in `packages/remote-ui`/`packages/remote-app`: audit at U9 start (the client handoff doc predates those packages landing).
- MCP machine attribution under remote project configs: what the runtime can already report determines how much U7 has to add.
- The CSP revision to pin and the host embedding path: the draft is 0.1 and the implementation is unpublished; pinning happens at U8 start.

---

## Output Structure

    packages/gui/
      README.md              # what this package is; links to UPSTREAM.md
      UPSTREAM.md            # pinned commit, provenance, divergence ledger, sync guidance
      LICENSE                # upstream MIT notice, preserved
      NOTICE                 # upstream trademark notice, preserved
      src/                   # the workspace UI (imported, then adapted)
      src-tauri/             # Rust shell: pty, fs, git/worktrees (trimmed)
      docs/                  # upstream docs worth keeping (minus remote-access.md)
      test/                  # upstream suites as they exist; new tests alongside

---

## High-Level Technical Design

> *This illustrates the intended approach and is directional guidance for review, not implementation specification.*

```mermaid
flowchart LR
  UI["Workspace surfaces<br/>(projects, tabs, editor,<br/>terminal, diffs)"] --> AD["Harness adapter contract<br/>(retained seam)"]
  AD --> SH["Supercode harness entry"]
  SH --> SDK["@supercode/client"]
  SDK --> SRV["Supercode server<br/>(session authority)"]
  NAT["Native side<br/>(Tauri: pty, fs, git)"] --- UI
  PANELS["MCP + context panels"] --> SDK
```

Reconnect lifecycle the surfaces must render (statuses are user-visible states, not internals):

```mermaid
flowchart LR
  CON["connected"] -->|"stream drops"| REC["reconnecting"]
  REC -->|"resync from durable<br/>projections + refetch<br/>approvals"| CON
  CON -->|"server restart or<br/>unreachable"| OFF["disconnected<br/>(visible, send disabled)"]
  OFF -->|"operator acts or<br/>server returns"| REC
```

---

## Implementation Units

```mermaid
flowchart TB
  U1 --> U2 --> U3 --> U4
  U4 --> U5
  U4 --> U7
  U4 --> U8
  U5 --> U9
  U1 --> U6
  U5 --> U10
  U6 --> U10
  U7 --> U10
  U8 --> U10
  U9 --> U10
```

### U1. Import and land the fork

**Goal:** Monocode exists inside the repository as `packages/gui`, builds under the repo toolchain, carries its provenance and license, and the policy documents that would otherwise make it a violation are amended.

**Requirements:** R1

**Dependencies:** None

**Files:**
- Create: `packages/gui/**` (imported upstream tree, then adapted)
- Create: `packages/gui/UPSTREAM.md` (pinned commit, provenance section mirroring `packages/core/src/github-copilot/README.md`, divergence ledger, sync guidance)
- Create: `packages/gui/README.md` (package orientation, points at `UPSTREAM.md`)
- Delete: `packages/gui/package-lock.json` (root `bun.lock` becomes the only lockfile)
- Modify: `AGENTS.md` (TUI-first statement amended: the TUI stays the reference interface; `packages/gui` is a supported client; add the package to the implementation-changes list)
- Modify: `docs/upstream.md` (removed-surfaces table gains a pointer to the Monocode fork and its ledger)
- Modify: `docs/plans/2026-10-13-002-feat-remote-control-plan.md` (one-line cross-reference: desktop client now planned separately; that plan's R11 is unchanged for its own release)
- Modify: `README.md` (interface inventory sentence)
- Create: `packages/gui/tsconfig.json` (extends `@tsconfig/bun`, with DOM/react lib overrides as `packages/remote-ui/tsconfig.json` does)
- Create: `packages/gui/test/import-boundaries.test.ts` (asserts the package never imports `core` or `server`)
- Test: `packages/gui/test/**` (upstream suites, unchanged at import)

**Approach:**
- Import the upstream tree as a snapshot at a recorded commit; do not rewrite attribution, license files or `NOTICE`.
- Adopt the repo's package conventions (`@supercode/gui`, `private`, `type: module`, version matching siblings, exports to `./src/*.ts`) without flattening the upstream `src/`/`src-tauri/` layout.
- Wire the package into the repository's real gates: a `test` script that runs Vitest (ledger-recorded deviation) reached by `bun turbo test`, a `typecheck` script running `tsgo`, Prettier formatting at the repo settings, and oxlint scope. Biome covers only `plugins/**` today — either extend its `files.includes` to the new package or keep the repo's Prettier/oxlint posture; decide, then record the choice in the ledger.
- Rust has no precedent in this tree: the Tauri/Cargo build stays outside the Bun and turbo pipelines, `bun install` must not own it, and `packages/gui/UPSTREAM.md` must document how the native half is built, tested and gated (or not) in CI.
- Replace upstream's own lint/format posture with the repo's where the build permits; upstream has no ESLint/Prettier config to fight.
- Budget for dependency pinning friction: `bunfig.toml` requires exact versions and refuses packages published under three days ago; prefer catalog versions (React 19.2.3 and react-dom are already catalogued).
- Add a provenance assertion check: a diff of `packages/gui` against the pinned upstream commit must show only the enumerated import edits.

**Patterns to follow:**
- `packages/remote-client/package.json`, `packages/remote-ui/package.json` (package shape)
- `packages/core/src/github-copilot/README.md` (provenance section)
- `.github/workflows/check.yml`, `.github/workflows/test.yml` (gates)

**Test scenarios:**
- Integration: root `bun install` resolves `packages/gui` with no lockfile conflict; root `bun run check` includes the package's typecheck and lint.
- Integration: the imported suite runs through the package's `test` script and its baseline pass/fail state is recorded in `UPSTREAM.md` (a failing baseline is recorded, not hidden).
- Integration: the provenance diff check passes — only enumerated edits differ from the pinned commit.

**Verification:**
- `packages/gui` builds and runs `dev` from a clean clone in this repo; `AGENTS.md` no longer contradicts the tree; the ledger names the pinned commit and every deviation made during import.

---

### U2. Trim to the preserve-set

**Goal:** The imported package contains only the preserve-set plus what it takes to run it: the nine non-retained providers, the SSH remote host, and the extras are gone, and what remains still builds.

**Requirements:** R2

**Dependencies:** U1

**Files:**
- Delete: `packages/gui/src/integrations/harness/providers/{antigravity,cursor,devin,fx,grok,hermes,omp,pi}/**`
- Delete: `packages/gui/host/**`, `packages/gui/docs/remote-access.md`, `packages/gui/src-tauri/src/remote*.rs`, `packages/gui/src-tauri/src/ssh_askpass.rs`, remote bootstrap scripts under `packages/gui/src-tauri/`
- Delete: extras — Monos, inbox, notes, orchestration, `/operator` surface, usage chips (exact file set identified at trim time from `packages/gui/src/features/**`)
- Modify: `packages/gui/src/integrations/harness/core/register.ts` and `registry.ts` consumers (registry lists only `claude`, `codex`, and the Supercode entry placeholder)
- Modify: `packages/gui/src-tauri/src/harness.rs` and per-provider Rust modules (remove provider-specific spawn/resolve paths; keep `claude` and `codex`)
- Modify: `packages/gui/src-tauri/Cargo.toml` (drop now-unused provider dependencies)
- Modify: `packages/gui/UPSTREAM.md` (ledger entries for every removal)

**Approach:**
- Delete by seam, not by grep: the provider registry, per-provider directories, Rust provider modules and UI affordances are four coordinated sets; the registry and its type contract decide what a "removed provider" means.
- Keep the `HarnessAdapter` contract, its transports and the `opencode` adapter files until U3 replaces them with the Supercode entry — deleting the template before its replacement exists costs more than it saves.
- Remove UI affordances that only make sense with the removed set (usage chips, provider account surfaces) in the same unit so no screen renders a dead path.
- Record in the ledger which upstream screens were deleted versus adapted; this is what a future sync reads first.

**Patterns to follow:**
- `packages/gui/src/integrations/harness/core/register.ts` (single registration point)
- `monocode:src-tauri/src/harness.rs` upstream structure (what per-provider handling looks like, to know what it costs to keep)

**Test scenarios:**
- Happy path: the app builds and runs with only `claude`, `codex` and the Supercode placeholder in the registry; provider pickers render only registered entries.
- Edge case: the registry is asserted closed — a test asserts the registered provider set equals the expected set, so a removal cannot silently leave a dangling reference.
- Error path: referencing a removed provider id (config, saved session metadata from before the trim) falls back to a safe default rather than crashing.
- Integration: `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test` pass after Rust-side removals; the upstream web suite still passes.

**Verification:**
- No path in the tree imports a removed provider or host module; the ledger lists every deletion; the app builds and runs on macOS.

---

### U3. Supercode harness entry and provider selection

**Goal:** Supercode is the agent runtime behind the retained adapter contract: sessions, providers and models come from the Supercode server, and the GUI can start and drive a real session.

**Requirements:** R3

**Dependencies:** U2

**Files:**
- Create: `packages/gui/src/integrations/harness/providers/supercode/**` (adapter, transport, catalog, text/title plumbing — modeled on the `opencode` provider directory)
- Delete: `packages/gui/src/integrations/harness/providers/opencode/**` (its transport shape is the template for the Supercode entry, then the stale adapter goes)
- Modify: `packages/gui/src/integrations/harness/core/{registry.ts,register.ts,types.ts}` (Supercode registered as the default entry; `claude` and `codex` remain secondary)
- Modify: `packages/gui/src/features/providers/**` and `packages/gui/src/features/sessions/model/models.ts` (provider and model catalogs sourced from the Supercode server, not baked-in per-provider catalogs)
- Modify: `packages/gui/package.json` (add `@supercode/client` as a workspace dependency)
- Test: `packages/gui/src/integrations/harness/providers/supercode/*.test.ts`
- Test: `packages/gui/test/server-connection.test.ts`

**Approach:**
- Build the entry on the adapter contract; keep the transport behind the adapter so the UI never learns Supercode-specific vocabulary — the GUI talks sessions and activity, the adapter translates.
- Find the server the way every other client does: the registration file under `~/.local/state/supercode/` (URL, PID, password, mode 0600) or an explicit server URL plus password; the transport wraps `@supercode/client`'s promise client.
- Source provider/model lists from the server at runtime; delete the baked-in per-provider catalogs the trim left behind when the server supplies them.
- Handle the server-not-running case as a first-class state (offer start/connect), never as a crash or a silent empty list.
- Keep `claude` and `codex` on their upstream adapters untouched in this unit; they are not re-verified here beyond the registry assertion from U2.

**Patterns to follow:**
- `monocode:src/integrations/harness/providers/opencode/opencodeService.ts` + `opencodeClient.ts` (HTTP+SSE service adapter shape)
- `packages/client` (the dependency the adapter's transport wraps; browser-clean promise root)

**Test scenarios:**
- Happy path: with the server running, starting a session in the GUI creates a server-side session, streams activity, and shows the agent's edits.
- Error path: with the server absent, the GUI shows a start/connect affordance and no session state is fabricated.
- Integration: a session started in the GUI is visible in the TUI session list, and a session started in the TUI is openable in the GUI — one server, two clients.
- Edge case: server restart mid-session surfaces as a disconnected state (deep behavior proved in U5).

**Verification:**
- A real Supercode session runs end to end from the GUI on a sample project, with the server as the only executor; provider and model pickers match what the server reports.

---

### U4. Session, activity and approval surfaces

**Goal:** The daily loop is usable: sessions listed and started, live activity visible alongside files and terminal, approvals and input requests answerable, work stoppable and resumable.

**Requirements:** R4

**Dependencies:** U3

**Files:**
- Modify: `packages/gui/src/features/sessions/**` (session list, session view, new session)
- Modify: `packages/gui/src/features/workspace/**` (activity surface placement alongside files and terminal)
- Create: `packages/gui/src/features/approvals/**` (pending approvals and input requests; answer actions)
- Modify: `packages/gui/src/integrations/harness/providers/supercode/**` (activity, approval and control events from the server)
- Test: `packages/gui/src/features/approvals/**/*.test.ts`
- Test: `packages/gui/src/features/sessions/*.test.ts`
- Test: `packages/gui/test/session-loop.test.ts`

**Approach:**
- Render activity from the server's projections rather than accumulated client state; the client's job is display order and grouping (assistant output, tool calls and results, subagent and workflow rows, status transitions).
- Approvals are rendered from a re-fetchable list, never cached; answering posts the response and the list re-derives from the server.
- Provide an approval-producing plugin for the acceptance path (smallest existing plugin or a fixture with a `permission.evaluate` hook); without one the panel is correct but empty — record this in the spawn docs.
- Keep stop/resume behind the runtime's actual capabilities; absent capability is shown as unavailable, not emulated.

**Patterns to follow:**
- `packages/core/src/permission.ts` (server-owned pending state)
- `packages/remote-ui/src/screens/session.tsx` and `.../sessions.tsx` (how the remote UI renders the same state)
- `docs/tui-interfaces.md` (state vocabulary: offline/empty/reconnecting/waiting must never merge)

**Test scenarios:**
- Happy path: start a session, watch assistant output and tool calls, answer an approval, see the work continue, stop and resume.
- Edge case: two clients on one session (GUI plus TUI) both show live state; an approval answered in the TUI disappears from the GUI list on re-fetch rather than lingering.
- Error path: an approval that no longer exists is dismissed locally without a blocking modal loop; a rejected prompt does not wedge the session.
- Integration: covers origin AE1's approval half — approval answered after a client attach/resync still applies to the same session.

**Verification:**
- Origin F1's steps run in the GUI without the TUI open: open project, start session, watch, approve, edit, diff, complete.

---

### U5. Reconnect and resync

**Goal:** Losing the connection, the GUI or the server never duplicates work, loses an approval silently, or lies about state.

**Requirements:** R5

**Dependencies:** U4

**Files:**
- Create: `packages/gui/src/integrations/harness/providers/supercode/connection.ts` (state machine and resync; mirrors the platform-neutral precedent)
- Modify: `packages/gui/src/features/sessions/**` (status rendering; disabled send while unreachable)
- Modify: `packages/gui/src/features/approvals/**` (re-fetch on attach and after resync)
- Test: `packages/gui/src/integrations/harness/providers/supercode/connection.test.ts`
- Test: `packages/gui/test/reconnect.test.ts`

**Approach:**
- Adopt the repo's settled resync vocabulary (`anchor_unavailable | queue_overflow | machine_restarted`) and rebuild from the durable message projection (`session.messages` cursors plus the durable `session/:id/log` replay with `after`/`follow`) together with re-fetched `session.active`, `inbox.list` and `permission.list`; never resume from the volatile event stream alone.
- Mirror the precedence in `packages/remote-client/src/connection.ts` for statuses, timings and bounded history rather than inventing a second model; do not compare `Event.Seq` with `session_message.seq`.
- Composer text survives disconnection and send is disabled while unreachable — nothing silently queues.
- A second client's answer to the same approval gets NotFound — there is no `already_resolved` conflict code and no second lock may be added, so the GUI treats that response as already-resolved and dismisses its local prompt.
- After a server restart (approvals are in-memory and gone), the GUI shows the session's real state and an empty approval list without an error loop.

**Patterns to follow:**
- `packages/remote-client/src/connection.ts` (platform-neutral connection semantics)
- `packages/client/src/solid/connection.ts` (status values and timing constants)
- `packages/remote/src/relay.ts` (`cursorAfter` — the only cursor translation)

**Test scenarios:**
- Happy path: covers origin AE1 — with a running session and a pending approval, close the GUI, reopen it, reconnect: activity is current, the approval is answerable, and no step re-executes.
- Edge case: covers origin AE2 — with the server unreachable, typed prompt text is retained, send is disabled, and a visible disconnected state is shown.
- Edge case: event queue overflow forces a resync instead of a silent gap; an unavailable anchor surfaces as a resync, not a partial view.
- Error path: server restart with a pending approval → approval list is empty, session state is truthful, no modal loop.
- Integration: reconnect during active agent work — the work continues server-side and the GUI attaches to it mid-flight without duplicating turns.

**Verification:**
- Origin F2 completes: disconnect, reconnect, no duplication, no silent loss; the status vocabulary is visible and honest in the UI.

---

### U6. Stacked multi-file diff presentation

**Goal:** Diffs present the whole change as one scrollable sequence instead of one file at a time.

**Requirements:** R6

**Dependencies:** U1

**Files:**
- Modify: `packages/gui/src/features/source-control/ui/{UnifiedDiffView.tsx,WorkingTreeDiff.tsx,SessionChangesDiff.tsx,CommitDiff.tsx,GitChangesPanel.tsx}` (audit, then route through one stacked renderer)
- Test: `packages/gui/src/features/source-control/ui/*.test.ts`

**Approach:**
- Audit the existing diff surfaces first; the requirement is the presentation (one scrollable sequence of collapsible file sections with per-file and total change counts), not a specific component, and one shared renderer should serve session changes, working tree and commits.
- Keep large-diff behavior honest: virtualization or progressive rendering where needed, with a clear state rather than a frozen view.
- This unit is independent of the agent-surface work and can proceed in parallel after the import lands.

**Patterns to follow:**
- `monocode:src/features/source-control/ui/UnifiedDiffView.tsx` (existing diff rendering)
- `packages/tui` diff presentation for state vocabulary consistency (what "no changes" and "loading" look like)

**Test scenarios:**
- Happy path: a change touching several files renders as one sequence; each file section collapses and expands; counts are correct per file and in total.
- Edge case: a large change still scrolls responsively and shows a bounded, honest state while rendering.
- Edge case: no changes and single-file changes render sensibly (no empty chrome).
- Integration: session-changes, working-tree and commit views all present through the same renderer.

**Verification:**
- The origin's diff ask is visible in the app: multiple files stacked on the right, one scroll, sections collapsible.

---

### U7. MCP management panel

**Goal:** MCP servers are managed from the GUI with scope and machine made explicit, over existing runtime capability.

**Requirements:** R7

**Dependencies:** U4

**Files:**
- Create: `packages/gui/src/features/tools/**` (server list, add/remove, auth, enable/disable, state, errors, log path)
- Modify: `packages/gui/src/integrations/harness/providers/supercode/**` (expose `mcp.*` calls through the client; only if a gap forces it, extend protocol and regenerate)
- Test: `packages/gui/src/features/tools/*.test.ts`

**Approach:**
- Use the existing `mcp.*` endpoints and the global/project scope model; display Claude-imported servers as read-only with their provenance.
- Respect the incident learnings: show connection state and scope, allow restart/reconnect, retry timed-out cold starts in the UI rather than hanging, and never present a missed connection as a server failure.
- Make machine and scope explicit for each entry (origin AE3); where attribution under remote project configs is not yet available, state what is known and mark the rest as unknown rather than guessing.
- Logs are files today, not an endpoint (`~/.local/share/supercode/log/`): v1 renders the structured status union (`connected | pending | disabled | failed | needs_auth`) with the last error and surfaces the log path (or a copy-out) for the local machine; a log endpoint is a protocol change deferred unless the acceptance drill demands it.

**Patterns to follow:**
- `packages/protocol/src/groups/mcp.ts` (endpoint surface)
- `docs/settings.md` (global config ownership; secrets live in the credential store, never in config files)
- `packages/tui` MCP settings surface (what the runtime already exposes)

**Test scenarios:**
- Happy path: covers origin AE3 — a global server and a project-scoped server both list with their scope and machine; add, auth, disable, remove round-trip against the real endpoints.
- Edge case: Claude-imported servers render read-only and cannot be edited from the panel.
- Error path: a cold start that times out shows a retryable state and does not wedge the panel; a crashed server shows state and logs without killing session work.
- Integration: a server added in the GUI is visible to a session and in the TUI settings surface; a server disabled in the GUI is unavailable to new sessions.

**Verification:**
- Origin F3 completes from the GUI; no new server API was added unless the panel proved a gap, and any such change went through client regeneration.

---

### U8. Context servers and the context inspector

**Goal:** Context servers can be installed and managed through the GUI, and a request's context selection is explainable — provenance, omissions, budget — with no bundled provider.

**Requirements:** R8

**Dependencies:** U4

**Files:**
- Create: `packages/gui/src/features/context/**` (install/manage surface, inspector)
- Create/Modify: the CSP host integration in the runtime (candidate: a new `packages/context`; otherwise inside `packages/server` — decided at U8 start, with the client regenerated if the public protocol changes)
- Create: `packages/gui/test/context-inspector.test.ts`
- Modify: `packages/gui/UPSTREAM.md` (ledger: new surface, not an upstream adaptation)

**Approach:**
- Pin the CSP revision first; treat the protocol as experimental and follow it literally — no GUI-only semantics invented on the wire.
- Bring a sample provider through the same install surface an operator would use; the fixture proves install → selection → receipt without shipping a bundled provider.
- The inspector reads host-local dispatch results (receipts are best-effort on the wire and local-only once closed): per request, the selected items with provenance (provider, id, revision, source), what was omitted or rejected and why, and the budget/accounting the host reports.
- Handle the protocol's honest states: `no_context`, omitted-budget, rejected-invalid render as distinct outcomes, not as failures.
- Local stdio servers only in v1; remote transport is not attempted.

**Patterns to follow:**
- CSP 0.1 draft conformance cases (`packages/conformance` equivalent upstream in `context-server-protocol`) for what must hold
- U7's panel conventions (install, scope, enable/disable, state) so tools and context read as one family

**Test scenarios:**
- Happy path: covers origin AE4 — install the sample provider through the surface, run a session, open the inspector, and see that provider's items with revision and source, the omissions, and the budget accounting.
- Edge case: a provider that returns nothing renders an honest `no_context` outcome; a malformed item shows as rejected rather than breaking the session.
- Error path: a provider that crashes leaves the session unaffected and its state visible in the panel.
- Integration: context selection is visible for a real model request in a session, not only in a fixture harness.

**Verification:**
- Origin F4 completes; a provider added through the GUI contributes to a session and is explained in the inspector; no context provider is bundled.

---

### U9. Remote control subset

**Goal:** The web/mobile clients can pair, watch, steer, answer and read diffs over the same execution state as the desktop.

**Requirements:** R9

**Dependencies:** U4, U5

**Files:**
- Modify: `packages/remote/src/relay.ts` (widen the served method set for the control subset)
- Modify: `packages/control/src/methods.ts` (allowlist alignment where the widening requires it)
- Modify: `packages/remote-ui/src/screens/**` (whatever the audit shows is missing: approvals, live streaming, activity, diff reading)
- Modify: `packages/remote-app/**` (shell wiring, pairing/session entry points)
- Modify: `packages/remote-client/**` (only if the connection model needs the same resync vocabulary already implemented elsewhere)
- Test: `packages/remote-ui/test/**`, `packages/remote-app/test/**`
- Modify: `packages/gui/UPSTREAM.md` (ledger entry if any shared component or convention is mirrored)

**Approach:**
- Audit first, then widen: the machine relay serves seven methods today while the control-plane allowlist already names seventeen; approvals, diffs and `session.create` return `unsupported` by design, and the client screens have no approvals surface and no live streaming yet. Extending the served set is the larger half of this unit and lands first.
- Build only the control subset — pair, watch activity, steer, answer approvals and input requests, read diffs — reusing the desktop's state model, status vocabulary and resync semantics rather than inventing a second one.
- This unit advances the remote-control plan's own requirements and lands in the shared layer; the machine-side widening and the client screens may land as separate pull requests.
- Respect the environment limit honestly: web build plus code-level checks are the v1 verification bar; device verification is deferred (see Scope Boundaries).
- Do not add a second approval lock or a second cursor translation; if a gap appears, fix it once in the shared layer.

**Patterns to follow:**
- `packages/remote-client/src/connection.ts`, `packages/remote-ui/src/screens/{session,sessions,diff}.tsx`
- `docs/plans/2026-10-13-002-feat-remote-control-plan.md` (R4-R7: activity, review, approvals, reconnect)

**Test scenarios:**
- Happy path: pair, open a session, watch live activity, steer with a message, answer an approval, read a diff — against the same session visible in the desktop.
- Edge case: two clients (desktop plus phone) on one session see consistent state; an approval answered on one is gone from the other on re-fetch.
- Error path: an unreachable machine shows an honest state; no silent queueing.
- Integration: relay widening is covered at the connector layer (machine half), not only through client screens.
- Integration: a session started on the desktop is controllable from the phone and vice versa, with no duplicated execution.

**Verification:**
- Origin F5 completes on the web build; the flows render the same execution state as the desktop client; device verification is explicitly deferred, not claimed.

---

### U10. End-to-end acceptance and adversarial review

**Goal:** v1's claims are demonstrated end to end, and the demonstration survives an adversarial pass.

**Requirements:** R10

**Dependencies:** U3, U4, U5, U6, U7, U8, U9

**Files:**
- Create: `docs/plans/2026-10-16-supercode-gui-acceptance.md` (the acceptance runbook and its results)
- Modify: `packages/gui/UPSTREAM.md` (final divergence ledger state)

**Approach:**
- Run the origin's success criteria as drills, not as a checklist: a day-in-the-life desktop run (no TUI), a reconnect drill (AE1, AE2), an MCP drill (AE3), a CSP drill (AE4) and a remote drill (F5).
- Adversarial pass with the failure modes this repository has already met: server restart mid-session, event queue overflow, approval races between clients, a vanished approval, a cold MCP start that times out, a context provider that crashes, a large multi-file diff.
- Record what could not be verified in this environment (device builds, signing) as explicit deferrals rather than silent gaps.
- No new features land in this unit; defects route back to their unit.

**Test scenarios:**
- Happy path: each drill completes against a real server and a real project.
- Error path: each adversarial fault produces an honest UI state and no data loss or duplicated execution.
- Integration: the drills run with the TUI open in parallel on the same sessions, proving both clients coexist.
- Regression: the TUI's own behavior is unchanged by the trim and the new client (run the existing TUI smoke path).

**Verification:**
- The origin's success criteria are each demonstrated or explicitly deferred; the acceptance doc records what was observed (states and outcomes) and the ledger is final.

---

## System-Wide Impact

- **Interaction graph:** a new workspace package joins the install, lint, typecheck and test pipelines; the server and core gain the CSP host integration (U8); the protocol changes only if U7 or U8 proves a gap, in which case the generated client is regenerated rather than hand-edited.
- **Error propagation:** connection and service failures surface as explicit UI states (disconnected, retrying, unavailable) and never as fabricated success; approvals that vanished are dismissed locally.
- **State lifecycle risks:** the two real risks are duplicate execution on reconnect (mitigated by the server being the only owner and by rebuilding from projections) and stale approval prompts (mitigated by never caching and dismissing locally).
- **API surface parity:** the TUI is untouched; the remote clients are extended in place and share the state model; `claude` and `codex` behavior in the GUI is unchanged from upstream Monocode in v1. Widening the remote relay allowlist touches a shared surface that also serves the remote-control plan — change it once, there.
- **Integration coverage:** unit tests cannot prove the reconnect and multi-client scenarios; U5 and U10 carry them, and U10 runs them with the TUI open in parallel.
- **Unchanged invariants:** server-owned session, approval and task state; local permission policy is never widened by a client; no runtime calls to Anomaly/OpenCode-operated services; dependency direction (clients reach the server only through `@supercode/client`).

---

## Risks & Dependencies

| Risk | Mitigation |
|------|------------|
| Import (≈200k LOC, Rust + JS) breaks repository gates on landing | Land as its own package with its own test/typecheck scripts; scope repo-wide lint configs to it explicitly; record a failing baseline in the ledger rather than blocking the import on a green suite |
| Provider removal reaches deeper into Rust than expected | Delete by seam (registry, provider dirs, Rust modules, UI affordances) in one unit; `cargo clippy`/`cargo test` gate the result; keep `claude`/`codex` on untouched upstream adapters |
| Approvals render empty because nothing produces `ask` in this fork | Ship an approval-producing plugin (existing or fixture) as part of U4; document it where sessions are spawned |
| CSP draft churn or missing conformance | Pin a revision at U8 start; treat as experimental; keep the management surface and inspector decoupled from provider specifics |
| Reconnect semantics drift from the repo's settled model | Reuse the vocabulary, timings and the single cursor translation rather than inventing a second model; U5 tests target the settled states |
| Expo/native toolchain unavailable in this environment | Web build plus code-level checks are the U9 bar; device verification is an explicit deferral, not a claim |
| Upstream Monocode velocity makes future syncs costly | Narrow divergence and the ledger; keep the UI diff small by keeping Supercode behind the adapter contract; sync cadence remains open (origin) |
| Tauri desktop builds are not verifiable in CI (signing, notarisation) | Acceptance runs a local build; release packaging and signing are follow-up work |
| The remote unit is larger than it looked: the machine relay serves 7 of the 17 allowlisted methods, and the client screens lack approvals and live streaming | Make relay widening the unit's first landing and test it at the connector layer; coordinate with the remote-control plan rather than duplicating |
| A Rust/Tauri build has no precedent in this monorepo | Keep the native build outside the Bun/turbo gates; document how it is built and verified in `packages/gui/UPSTREAM.md` |

---

## Documentation / Operational Notes

- `AGENTS.md` gains the desktop-client exception and the package in its implementation-changes list; `docs/upstream.md` points at the Monocode ledger; `README.md`'s interface inventory is corrected.
- `packages/gui/UPSTREAM.md` is the single source of truth for the pinned commit, provenance and divergence; every unit appends to it.
- The remote-control plan gets a one-line cross-reference noting the desktop client is planned separately; that plan's own release scope is unchanged.
- Add a short note where sessions are spawned (developer docs or the package README) that approval prompts require a `permission.evaluate` plugin in this fork.
- No new deployment surface is introduced by v1; the desktop app is built and run locally.

---

## Sources & References

- **Origin document:** [docs/brainstorms/2026-10-16-supercode-gui-requirements.md](../brainstorms/2026-10-16-supercode-gui-requirements.md)
- Monocode upstream: `github.com/hardbeat920/monocode` (MIT, Copyright (c) 2026 Nick)
- CSP: `github.com/superaligned-to/context-server-protocol` (0.1 draft)
- Remote control: [docs/plans/2026-10-13-002-feat-remote-control-plan.md](2026-10-13-002-feat-remote-control-plan.md), [docs/plans/2026-10-15-003-remote-control-client-handoff.md](2026-10-15-003-remote-control-client-handoff.md)
- Client and protocol surfaces: `packages/client`, `packages/protocol`, `packages/remote-client`, `packages/remote-ui`, `packages/remote-app`
- Provenance precedent: `packages/core/src/github-copilot/README.md`, `packages/core/src/database/drizzle/README.md`
