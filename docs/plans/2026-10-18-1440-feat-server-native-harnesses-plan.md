---
title: Server-Native Harnesses - Plan
type: feat
date: 2026-10-18
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
deepened: 2026-10-18
---

# Server-Native Harnesses - Plan

## Goal Capsule

- **Objective:** An operator can start, supervise, answer, stop, and recover Codex or Claude Code work from any supported Supercode client while the Supercode server remains the only execution authority.
- **Means:** Bind a dedicated server-side harness runtime to Supercode sessions, expose its durable state through the normal client contract, and retire GUI-owned harness execution. (KTD1, KTD6)
- **Authority:** The user's server-first direction and the repository's TUI-first, server-backed architecture take precedence over preserving the GUI adapters' internal shape.
- **Execution profile:** This is a cross-package, persistence-changing migration. Land the domain and lifecycle contracts before either provider adapter or client migration.
- **Stop conditions:** Do not claim completion while the GUI or Tauri process can launch, own, or recover Codex/Claude work; while a crash can replay an uncertain provider input; or while TUI and GUI cannot reconstruct the same server state.

---

## Product Contract

### Summary

Move the retained Codex and Claude Code harnesses from the desktop GUI into the Supercode server. A harness-backed conversation remains a Supercode session, but its external process lifecycle, runtime settings, pending input, recovery, and provider-worker state live on the server. The GUI, TUI, and existing remote consumers read and control that shared state through typed server APIs.

### Problem Frame

The GUI currently owns Codex and Claude Code processes, protocol callbacks, resume identifiers, binary paths, project defaults, and most live activity in browser and Tauri memory. That makes the GUI a second execution authority and prevents other clients from truthfully showing all active server work.

The existing native session runner cannot be used as a disguise for an external CLI. Its execution claims intentionally restart interrupted native work, while an external CLI may have completed filesystem work after Supercode loses contact. The server needs a dedicated external-runtime lifecycle that keeps that uncertainty visible.

### Actors

- A1. **Operator:** Starts a harness session, observes work, answers a request, interrupts it, or explicitly resumes a recoverable conversation.
- A2. **Supercode server:** Validates configuration, owns the process group and protocol adapter, persists durable facts, and authorizes client commands.
- A3. **Codex or Claude Code child:** Performs provider-owned work under a server-owned launch and reports provider-specific activity.
- A4. **TUI, GUI, and remote clients:** Render server state and submit authorized commands. They never become a process owner.

### Product Key Decisions

- **Server-owned harness authority.** The server owns Codex and Claude Code harnesses; the GUI is a client rather than an execution host. (session-settled: user-directed — chosen over GUI-owned Codex/Claude adapters: every active project and session must be visible from the server.) Governs R1, R2, R8, R9.
- **Narrow first release.** The first release launches only server-created local Codex and Claude processes, with no arbitrary-process adoption or remote-control expansion. (session-settled: user-approved — chosen over attach/import and broader remote process control: ownership and recovery remain auditable.) Governs R3, R4, R11.

### Requirements

**Server authority and state**

- R1. A Codex or Claude run must be created, owned, stopped, and reaped only by the server that launched its contained local process group; no client may attach to, enumerate, or take over an arbitrary existing provider process.
- R2. Every harness conversation must have a durable Supercode session identity, project and location association, immutable execution kind, provider binding, server-derived summary, and a strictly ordered, idempotently consumable harness-log watermark so every client can discover and reconcile the same active and historical work.
- R3. The harness domain must persist irreducible conversation, run, launch generation, dispatch, interaction, worker, terminal, and replay facts while keeping PIDs, streams, callbacks, parser buffers, and credential material process-local.
- R4. A harness session must permit one active provider run at a time, expose a version- and launch-qualified capability snapshot plus shared control matrix, and distinguish ready, running, waiting for input, stopping, terminal, and recovery-required states.

**Configuration, safety, and recovery**

- R5. The server must resolve binary selection, profile references, project defaults, provider options, and policy from server configuration, snapshot effective launch settings, and never return raw credentials or a copied inherited environment to a client. In v1, providers use only preconfigured server-local vendor credentials or profile references; clients receive redacted unavailable, misconfigured, or authentication-required status and never initiate provider login. Each child receives an explicit minimal allowlisted environment, not the server's inherited environment.
- R6. A server loss or ambiguous provider delivery must mark the affected run recovery-required without automatically replaying the input; an explicit recovery action may launch a new server-owned process and resume only a known provider conversation where supported. Recovery may launch only after the original server-owned containment group is confirmed exited.
- R7. Provider approvals and user questions must become durable, generation-correlated interactions with a redacted request display and explicit pending, answered, cancelled, expired, and recovery-required outcomes. Exactly one authorized response wins; an identical retry is idempotent and a stale or competing reply fails without reaching a replacement process.
- R8. Provider subagents and background work must appear as server-owned harness work records with parent relationships and bounded summaries. They must not be represented as native `TaskRunner` tasks or child Supercode sessions.

**Provider and client behavior**

- R9. Codex and Claude adapters must use supported, version-qualified CLI protocols, report unavailable, misconfigured, authentication-required, or incompatible state honestly, and never fall back to a removed or GUI-local transport.
- R10. The TUI and GUI must use the same generated client, atomically cursored server snapshots, replay semantics, action matrix, and read models for session discovery, activity, interactions, recovery, and configuration. During initial sync, stale reconciliation, or replay failure, clients show freshness truth and do not offer mutation controls until reconciliation succeeds. The GUI may keep layout, recents, favorites, and other cosmetics locally, but not runtime authority.
- R11. The public API must expose only configured, server-created harness sessions and their narrow controls. It must reject a location with `workspaceID`, and must not expose arbitrary executable paths, raw provider environments, credentials, PID attachment, or new remote-machine authority.
- R12. Existing GUI-local harness records must remain safe to inspect, but the release must not automatically import their profiles, resume IDs, or running processes into server ownership.

### Key Flows

- F1. **Configure and start a harness session**
  - **Trigger:** An operator chooses Codex or Claude Code for a new session.
  - **Admission rule:** The server accepts only implicit-local locations. A request with `Location.workspaceID` fails before workspace environment selection or process launch.
  - **Steps:** The client reads server capabilities and settings → the server validates the selected provider and local location → it snapshots the effective configuration, admits one run, and launches an owned process → the provider binding and normalized activity become visible.
  - **Outcome:** The run has one server owner and every client can find it. Covers R1, R2, R4, R5, R9, R10.
- F2. **Observe and reconnect**
  - **Reconciliation rule:** The server returns the projection snapshot and its log watermark from one consistent ordered read. The client applies idempotent, monotonic durable harness changes strictly after that watermark, and only then consumes live deltas. A reconnect or stream gap repeats that reconciliation; an expired cursor returns a fresh snapshot rather than a partial replay. The cursor is authoritative and live events are only an optimization.
  - **Trigger:** A client opens, reconnects, or switches to a project with active work.
  - **Freshness rule:** The client is `initial-sync` or `stale-reconciling` until snapshot and replay succeed, then `fresh` for live updates. On failure it is `replay-failed`, offers retry, and leaves mutation controls unavailable.
  - **Steps:** The client reads durable session and harness projections → renders current activity, workers, and pending interaction → subscribes for live deltas after its read cursor.
  - **Outcome:** Reconnection rebuilds truth from the server rather than a GUI callback cache. Covers R2, R3, R8, R10.
- F3. **Answer a provider request**
  - **Trigger:** A provider asks for approval or user input.
  - **Steps:** The adapter records a durable interaction before exposing it → an authorized client submits one correlated response → the server accepts it once and forwards it only to the matching live launch.
  - **Outcome:** A stale or competing answer cannot alter later work. Covers R3, R7, R11.
- F4. **Recover from server loss**
  - **Trigger:** The server exits after a provider input may have been sent.
  - **Recovery precondition:** The old server-owned containment group must be confirmed exited before a replacement launch can be admitted.
  - **Steps:** Startup finds the unfinished harness run → cancels its live-only handles and marks the run recovery-required → the operator explicitly reconciles and optionally resumes the known conversation in a new owned process.
  - **Outcome:** Supercode never silently sends an uncertain input twice. Covers R1, R3, R6.
- F5. **Stop provider work**
  - **Trigger:** The operator interrupts a run, removes a session, or the server shuts down.
  - **Steps:** The server targets only its registered launch and provider operation → waits for provider terminal state or uses its bounded forced-stop path → settles workers and interactions with a truthful terminal reason.
  - **Outcome:** No unrelated process is killed and clients see the same result. Covers R1, R4, R7, R8.

### Acceptance Examples

- AE1. **Covers R1, R2, R10.** Given the GUI starts a Codex session and then closes, when it reconnects, it shows the same server session and active run without starting a second Codex process.
- AE2. **Covers R3, R6.** Given the server crashes after writing an external prompt but before receiving a provider acknowledgement, when it restarts, the run is recovery-required and the prompt is not sent again automatically.
- AE3. **Covers R5, R9.** Given Codex is installed at an unsupported version, when an operator selects it, the server reports an incompatible capability state and the GUI never launches a local fallback.
- AE4. **Covers R7.** Given two clients answer the same pending approval, when the first accepted response reaches the matching process generation, the second response is rejected as settled or stale.
- AE5. **Covers R8.** Given Claude reports a provider subagent, when its parent run is visible in the TUI and GUI, both clients show the same child status without creating a native task or child session.
- AE6. **Covers R12.** Given an older GUI database contains a resumable local harness session, when the migrated GUI opens it, the record remains available as legacy history and its process or credentials are not adopted by the server.

### Success Criteria

- Closing, reconnecting, or changing between supported clients never creates a second execution of one accepted harness run.
- A server restart exposes uncertain provider work as uncertainty rather than claiming successful recovery.
- TUI and GUI display the same active harness sessions, pending interactions, and provider-worker relationships from server data.
- The desktop package has no remaining direct Codex or Claude process owner after the migration.

### Scope Boundaries

**Non-goals**

- No arbitrary-command harness platform, PID attachment, process discovery, or adoption of a provider process that this server did not create.
- No automatic replay of an ambiguous provider prompt, automatic import of GUI-local credentials, or implicit conversion of a native session into a harness session.
- No mapping provider workers onto `TaskRunner`, native task rows, or child Supercode sessions.
- No new remote-control permissions, remote binary management, or generic process API.
- No v1 remote workspace placement: a harness request carrying `Location.workspaceID` is rejected before any environment or process selection.
- No GUI- or TUI-initiated provider login, credential import, account reset, or inherited-server-environment forwarding. v1 uses server-local preconfigured vendor credentials and redacted readiness state only.
- No SDK dependency chosen solely to replace a currently supported CLI transport; Claude's removed V2 session API and Codex's removed MCP server are not compatibility fallbacks.

### Deferred to Follow-Up Work

- An opt-in, user-reviewed import flow for legacy GUI provider bindings, if product evidence later requires continuity beyond the read-only legacy archive.
- Additional external harness providers, cross-machine harness placement, and an explicit provider-worker-to-native-session product model.
- Rich remote configuration management beyond existing authorization and observation surfaces.

### System-Wide Impact

- **Data lifecycle:** The Harness domain owns the normalized transcript, input-admission record, run/launch generation, interactions, work tree, durable log revision, and replay watermark. The Session domain retains catalog identity and compact list summary; it does not synthesize native LLM steps for harness work.
- **Execution:** A harness coordinator owns a contained local process group per active server launch. Core rejects `Location.workspaceID` before `Environment` can select a workspace connection. A Core-level execution-kind compatibility matrix guards native prompt, synthetic input, skills, move, fork, import/export, environment, permissions, revert, interrupt, removal, and inbox entry points before they can create a native claim or orphan a harness child.
- **Recovery and process scope:** A server-boot harness recovery sweep runs separately from `SessionRestart`, terminalizes live handles, confirms owned containment has exited, and marks uncertain work recovery-required before requests are accepted. A launch remains owned by its harness coordinator for the server lifetime; location/config changes affect future eligibility, not an active child group.
- **Configuration:** Runtime-affecting provider selections leave GUI local storage and follow existing server config reload, normalize, patch, and precedence behavior. v1 reads credentials only from server-local vendor stores or configured profile references; it exposes redacted readiness instead of a client login flow. Each launch snapshots workspace/location, profile/config revision without secrets, provider/adapter/protocol/capability version, conversation ID, originating input/run, and monotonic generation.
- **Client boundary:** Schema, Protocol, Server, and generated Client become the only harness contract. A typed state/capability/control matrix defines which controls are visible or enabled for unavailable, ready, running, waiting, stopping, terminal, recovery-required, legacy-readonly, `initial-sync`, `stale-reconciling`, `fresh`, and `replay-failed` states. Harness snapshots and durable replay are the shared reconciliation contract; live events are an optimization. GUI stays within its client dependency boundary and the TUI remains the reference client.
- **Security:** Secrets stay at server-local vendor credential stores or explicit server profile references. A child gets only a documented allowlisted environment and needed provider/profile references. Public responses contain identifiers, redacted request displays, and status, never provider auth files, raw control payloads, or a complete inherited environment.

### Risks and Dependencies

| Risk or dependency | Effect if ignored | Planned response |
| --- | --- | --- |
| Codex app-server is experimental and its protocol is version-specific | A CLI update can break handshake, approvals, history, or steering | Pin supported contract ranges, probe the actual binary, record capabilities, and gate release on real-CLI integration tests. |
| A provider receives an input just before a crash | Retrying can duplicate messages or filesystem side effects | Record dispatch intent, preserve an indeterminate outcome, and require explicit recovery rather than replay. |
| Vendor profiles load ambient settings, hooks, or credentials | Moving only the current working directory changes user behavior or leaks authority | Make profile roots and setting inheritance explicit in server configuration and snapshot them at launch. |
| GUI migration leaves a hidden direct execution path | The GUI remains a second authority and creates divergent state | Add a removal gate and import-boundary coverage before deleting the native host code. |
| A volatile event subscription drops activity during reconnect | Users see a false idle state or miss an approval | Rebuild from durable snapshots and ordered changes before consuming live deltas. |
| A snapshot and replay cursor describe different durable points | A client can miss, duplicate, or act on stale state after reconnect | Create snapshot plus watermark from one ordered read; require monotonic idempotent log application, fresh snapshots for expired cursors, and disable mutations until reconciliation is fresh. |
| A Core call bypasses an HTTP-only execution-kind check | A harness session gains a native claim, unsafe input, or orphaned child process | Enforce the compatibility matrix in Core and cover every native entry point with wrong-kind tests. |
| Separate harness facts lack a canonical replay stream | Clients merge native state and external activity incorrectly after reconnect | Make the harness log and watermark a typed snapshot-and-replay contract correlated by session, run, and launch generation. |
| Provider child activity differs from Supercode task semantics | Incorrect cancellation, worktree, or recovery behavior | Persist separate harness work records and render them as external activity. |
| A server crash leaves a provider descendant alive | Recovery can create a second external execution | Launch every child in server-owned platform containment, verify containment exit before recovery, and exercise unclean server-loss cleanup on Windows and POSIX. |
| A provider inherits server secrets or client login behavior | A harness gains unrelated authority or clients regain an execution role | Use a minimal launch environment, redacted server readiness, and a static GUI/Tauri ban on provider login, credential, and process ownership. |

### Sources and Research

- Existing ownership and process patterns: `packages/core/src/session/execution.ts`, `packages/core/src/session/session.ts`, `packages/core/src/task/runner.ts`, `packages/core/src/mcp/stdio.ts`, `packages/core/src/persistent-pty/`, and `packages/gui/src/integrations/harness/core/`.
- Related product commitment: `docs/brainstorms/2026-10-16-supercode-gui-requirements.md`.
- Official provider constraints: [Codex app-server](https://developers.openai.com/codex/app-server), [Codex MCP-server removal](https://developers.openai.com/codex/mcp-server), [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference), [Claude Agent SDK session migration](https://code.claude.com/docs/en/agent-sdk/typescript-v2-preview), and [Claude settings](https://code.claude.com/docs/en/settings).

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Use a dedicated `HarnessExecution` coordinator linked to a session, not `SessionExecution` or `SessionRunner`.** An immutable execution-kind binding decides whether a session accepts native or harness controls. The harness coordinator gets its own active-run lock, launch lifecycle, and recovery path, while the ordinary session catalog remains the shared navigation surface. Current `SessionExecution` directly drains `SessionRunner` and preserves claims for automatic restart, which is unsafe after an uncertain external send. (session-settled: user-directed — chosen over GUI-owned execution: the server must own every harness lifecycle.) Governs R1, R2, R4, R6, R10.
  - **Boundary enforcement:** Creation atomically persists the immutable execution kind and harness binding. A Core compatibility matrix rejects wrong-kind native and harness entry points before any claim, input, or process action; handler checks alone are insufficient.
- KTD2. **Use separate durable conversation, run, launch, interaction, and work projections.** A provider conversation can outlive a process, a launch can serve several sequential runs, and a provider worker is neither a native task nor a session. Store only facts needed to reconstruct those projections; keep live transport state in the coordinator. Governs R2, R3, R7, R8.
  - **Read-model ownership:** Harness owns its normalized transcript, input admission, run/launch generation, interactions, work tree, and a durable per-session log watermark. Session owns catalog identity and summary only. A harness session either gets this read model or an explicitly documented read-only projection; it never ambiguously shares native inbox/message semantics.
  - **Correlation envelope:** Every provider event, work item, interaction, and side effect carries session, run, launch generation, provider/adapter/protocol/capability version, workspace/location, profile/config revision without secrets, conversation ID, and originating input when present.
- KTD3. **Give harness input its own idempotent admission and dispatch boundary.** It records the visible user input and harness run before the coordinator writes to a provider, then records provider acknowledgement separately when available. Native `Session.prompt` and its automatic native wake/recovery path do not run for a harness session. Governs R3, R4, R6.
  - **Interaction contract:** Persist the request before exposing it. Bind its allowed answer schema and redacted display to `runID`, launch generation, and interaction ID; atomically accept one matching response. An identical retry is idempotent, a competing reply conflicts, and a delivery that becomes uncertain is never resent after restart.
- KTD4. **Treat recovery as conversation reconciliation, not process resurrection.** Startup terminalizes live-only requests, marks unfinished work recovery-required, and permits a newly owned process to resume only a recorded provider conversation after an explicit operator command. It never attaches to a discovered PID or replays an uncertain run. Governs R1, R3, R6, R7.
  - **Containment rule:** Each launch uses platform-specific server-owned child containment that survives an unclean server exit. Recovery confirms that containment has exited before it can admit a replacement launch; otherwise it remains recovery-required and reports the condition rather than risking duplicate work.
- KTD5. **Make profile and policy configuration server-local and launch-snapshotted.** The config schema distinguishes global executable/profile references from project-level enablement and defaults. Provider credentials stay in their vendor-selected server-local stores, and a configuration edit affects later launches rather than mutating a live process. Governs R5, R9, R10, R11, R12.
  - **Authentication and environment rule:** v1 exposes only server-derived readiness for preconfigured vendor credentials or profile references; it does not add a provider-login workflow to either client. The process runner constructs a minimal allowlisted environment and never forwards the server's complete environment or unrelated secrets.
- KTD6. **Support providers through narrow version-qualified adapters.** Codex uses its current app-server contract over owned stdio with an explicit experimental capability state. Claude uses supported stream-JSON/control behavior, explicit permission and setting-source choices, and no removed V2 session API. Unsupported operations appear as capabilities rather than optimistic UI controls. Governs R4, R7, R9.
  - **Capability scope:** Publish a launch-profile-qualified snapshot that both clients render. v1 supports server-owned local launch, submission, normalized status/output, adapter-advertised interrupt or steer, typed provider interactions, explicit recovery of a recorded conversation, and read-only provider-work status. Remote placement, cross-server handoff, and direct provider-worker controls are later work. GUI/Tauri ownership, PID/process adoption, arbitrary CLI flags or raw control payloads, latest-session recovery, automatic replay, native Task/session mapping, and legacy-state authority are never v1 capabilities.
  - **Readiness scope:** The same snapshot reports available, unavailable, misconfigured, authentication-required, and incompatible state without exposing credential material or offering a client-owned login control.
- KTD7. **Expose harness state through the normal Schema → Protocol → Server → generated Client path.** Session list/detail responses carry execution kind and derived harness status; focused harness endpoints supply run, interaction, work, and recovery details. Server handlers enforce the existing location and authorization boundary, and no endpoint accepts an arbitrary command or provider secret. Governs R2, R7, R10, R11.
  - **Reconciliation and control rule:** Snapshot state and cursor come from one ordered durable boundary; replay items are monotonic and idempotent; an expired cursor requires a fresh snapshot. Schema also defines the shared state/capability/control matrix so TUI and GUI enable submit, interrupt, response, recovery, retry, and legacy-readonly actions identically.
- KTD8. **Make migration safe before making it convenient.** The GUI reads server sessions first and retains its previous local database only as a legacy archive. It does not auto-import a profile, conversation, process, or credential. Direct GUI adapters and Tauri harness ownership are removed only after server parity is proven. The existing Supercode adapter/transport is refactored or replaced as a thin generated-client bridge before any deletion; it is not mistaken for a provider-process owner. Governs R1, R10, R12.

### High-Level Technical Design

```mermaid
flowchart TB
  TUI[TUI] --> SDK[Generated Client]
  GUI[Desktop GUI] --> SDK
  REMOTE[Existing remote consumers] --> SDK
  SDK --> API[Protocol and Server handlers]
  API --> SESSION[Shared Session catalog and project identity]
  API --> HARNESS[Harness domain and read models]
  HARNESS --> COORD[HarnessExecution coordinator]
  COORD --> RUNNER[Location-scoped process runner]
  RUNNER --> CODEX[Codex app-server]
  RUNNER --> CLAUDE[Claude Code stream JSON]
  HARNESS --> STORE[(Durable harness projections)]
  STORE --> API
```

The session catalog provides identity and navigation. The harness domain owns external execution facts. The process runner owns only a live child group and provider protocol state.

A harness snapshot includes current projection state and a durable log watermark. Clients replay normalized harness facts after that watermark before attaching live updates, so a volatile event subscription can never be the sole recovery mechanism. On application boot, `HarnessRecovery` scans unfinished harness launches before request handling; it marks live-only state unavailable and never delegates those launches to native `SessionRestart`.

```mermaid
stateDiagram-v2
  [*] --> Ready
  Ready --> Launching: admit one run
  Launching --> Running: provider accepts launch
  Running --> Waiting: approval or question
  Waiting --> Running: matching response accepted
  Running --> Stopping: interrupt or removal
  Stopping --> Settled: provider terminal or forced stop
  Running --> Settled: provider completes
  Launching --> RecoveryRequired: server loss
  Running --> RecoveryRequired: server loss or uncertain dispatch
  Waiting --> RecoveryRequired: server loss
  RecoveryRequired --> Launching: explicit resume with known conversation
  RecoveryRequired --> Ready: operator abandons or starts fresh
  Settled --> Ready: server may park the owned process
```

### Output Structure

```text
packages/schema/src/
  harness.ts
  config/harness.ts
packages/core/src/harness/
  config.ts
  store.ts
  projector.ts
  execution.ts
  process.ts
  interaction.ts
  recovery.ts
  providers/
    codex.ts
    claude.ts
packages/protocol/src/groups/
  harness.ts
packages/server/src/handlers/
  harness.ts
```

The final module names may move to match existing package conventions, but the domain boundaries and dependency direction are fixed by KTD1, KTD2, and KTD7.

### Sequencing and Assumptions

- U1 establishes the atomic binding, durable-event registrations, generated migration state, configuration plumbing, and snapshot/replay contract before a provider can launch.
- U2 adds the process-local lifecycle and recovery boundary, including Core execution-kind guards. No provider adapter or UI migration should invent those contracts independently.
- U3 and U4 can proceed in parallel after U2 because they implement the same provider port behind separate protocol fixtures; re-home the GUI's parser/protocol fixtures into Core before U7 can delete their sources.
- U5 publishes the common contract, registers the harness application node and boot sweep, and gives the TUI a reference client before U6 changes the desktop UI.
- U6 makes the server session ID canonical for server-native GUI conversations and proves snapshot/replay parity. U7 deletes the superseded GUI/Tauri authority only after U6's server-backed flows work.
- U8 is the release gate. The exact supported CLI version ranges are implementation-time evidence derived from fixture and real-binary runs, not a promise based on a planning-time latest release.

### Alternatives Considered

- **Extend `SessionExecution` so it routes harness sessions to a new runner.** Rejected by the bake-off: the existing coordinator directly owns `SessionRunner` lifecycle, native inbox delivery, and restart claims. Making external uncertainty conditional inside it hides a separate recovery model in native execution code.
- **Keep the GUI/Tauri adapters and proxy their events to the server.** Rejected because the GUI would still own child processes, settings, and disconnect behavior, so another client could not be the authoritative observer.
- **Represent provider children as `TaskRunner` tasks or child sessions.** Rejected because `TaskRunner` creates native child sessions, jobs, agents, models, permissions, and worktrees that an external provider child never received.
- **Use removed or unstable provider APIs as compatibility fallbacks.** Rejected because Codex MCP server is removed and Claude's former V2 session API is removed; a fallback that cannot be supported would conceal incompatibility rather than reduce it.

---

## Implementation Units

### U1. Define the Harness Domain, Session Binding, and Configuration

- **Goal:** Create the schema and durable projection boundary that lets a Supercode session be native or server-owned harness work without conflating their execution semantics.
- **Requirements:** R1, R2, R3, R5, R7, R8, R12.
- **Dependencies:** None.
- **Files:** `packages/schema/src/harness.ts`, `packages/schema/src/config/harness.ts`, `packages/schema/src/{config.ts,index.ts,session.ts,session-event.ts,event-manifest.ts,durable-event-manifest.ts}`, `packages/core/src/harness/{sql.ts,store.ts,projector.ts,config.ts}`, `packages/core/src/session/{sql.ts,info.ts,projector.ts,store.ts}`, `packages/core/src/{config.ts,config/normalize.ts}`, `packages/core/src/database/{migration.ts,migration.gen.ts,schema.gen.ts,migration/<timestamp>_harness.ts}`, `packages/schema/test/{harness.test.ts,config.test.ts,event-manifest.test.ts}`, `packages/core/test/{harness-store.test.ts,harness-projector.test.ts,database-migration.test.ts,config/normalization.test.ts,config/update.test.ts}`.
- **Approach:**
  1. Define public provider, execution-kind, capability snapshot, redacted configuration/authentication readiness, shared action matrix, sync freshness, profile-reference, conversation, run, launch, interaction, harness-work, normalized transcript, and replay-cursor schemas under `packages/schema`, using opaque IDs for provider requests and process generations.
  2. Persist the immutable execution kind and harness binding atomically with `Session.Created`, its session row, `Session.Info`, and list projection. Guard against in-place conversion, retries, and concurrent creation leaving an orphan binding, per KTD1.
  3. Register `Harness.Event.DurableDefinitions` in the durable and public event manifests, then add event definitions and SQL projections for irreducible facts. Derive current run status, pending interaction, worker tree, session-list summary, snapshot watermark, and replayable harness log from them, per KTD2.
  4. Make the Harness read model canonical for a harness session. Define an atomic snapshot-plus-watermark read, strictly ordered idempotent durable log items, cursor-expired response, and reconstruction order correlated by session, run, and launch generation; do not rely on native message/inbox semantics implicitly.
  5. Add a focused `harness` config block through the existing config normalize, edit, reload, and precedence path: server-local executable/profile references and policy, plus project/location enablement and defaults. Model only redacted readiness for preconfigured server-local vendor credentials; do not model client login, credential import, or secret values in schemas, targeted updates, or APIs.
  6. Treat harness SQL as the source of truth and refresh generated migration/schema artifacts through the existing migration workflow. A config reload changes future launch eligibility without mutating a stored launch snapshot.
- **Patterns to follow:** `packages/schema/src/persistent-pty.ts`, `packages/schema/src/session-event.ts`, `packages/core/src/session/projector.ts`, `packages/core/src/config.ts`, and `packages/core/src/config/plugin/entry-observer.ts`.
- **Test scenarios:**
  - A native session and a harness session encode distinct immutable execution kinds.
  - A run projection reconstructs its active launch, provider binding, pending interaction, and worker parent relationship from ordered facts.
  - A second response to an already-settled interaction is idempotent only when it matches the winning response.
  - A global profile reference and project default resolve in precedence order without exposing credentials.
  - A config reload changes the next eligible launch while an existing run retains its snapshot.
  - Session-create retries and concurrent attempts cannot leave an orphan harness binding or mutate an established execution kind.
  - A client reconstructs a harness transcript, status, interaction, and work tree from snapshot plus durable changes after a watermark.
  - A snapshot and its watermark are transactionally consistent; duplicate or out-of-order replay items are harmless, and an expired cursor returns a fresh snapshot rather than partial state.
  - The shared action matrix maps each lifecycle, capability, and freshness state to the same allowed controls without leaking a provider credential or login operation.
  - An old database upgrades through the generated migration state with harness foreign-key cleanup and idempotence guarantees.
  - A JSONC-preserving config edit keeps sibling profile settings intact while excluding credentials from the public shape.
- **Verification:** Schema and projection tests prove the durable model can reconstruct shared client state without serializing a PID, credential, stream, or callback.

### U2. Build the Server-Owned Harness Lifecycle and Recovery Boundary

- **Goal:** Add the dedicated process-local coordinator that runs and recovers harness work safely while preserving the native session runtime unchanged.
- **Requirements:** R1, R3, R4, R5, R6, R7, R8, R11.
- **Dependencies:** U1.
- **Files:** `packages/core/src/harness/{execution.ts,runner.ts,process.ts,interaction.ts,recovery.ts,index.ts}`, `packages/core/src/{instance.ts,session/{execution.ts,execution/restart.ts,session.ts,prompt.ts,skill.ts,move.ts,environment.ts,revert.ts,inbox.ts}}`, `packages/core/test/{harness-execution.test.ts,harness-recovery.test.ts,harness-interaction.test.ts,session-execution.test.ts}`.
- **Approach:**
  1. Register `HarnessExecution` as the sole in-memory owner of a harness session's contained child group, active-run lock, protocol correlations, bounded output buffers, and launch/process generation registry. Use platform-specific server-owned containment that can be inspected after an unclean server exit.
  2. Keep native `SessionExecution` and `SessionRunner` native-only. Implement the Core compatibility matrix at native prompt, synthetic/skill input, move, fork, environment, permissions, revert, interruption, removal, and inbox boundaries; route public status and interruption by execution kind without creating a native claim for a harness run, per KTD1.
  3. Add a separate idempotent harness admission path that records visible input, correlation envelope, and run before provider dispatch, then records provider acknowledgement independently. Guarantee at-most-once local admission, never exactly-once provider execution, per KTD3.
  4. Persist provider requests before client exposure; resolve one allowed response only from the matching live `runID`/launch generation/interaction ID. Do not accept raw provider control payloads, auto-approve, or resend an answer with uncertain delivery.
  5. Reject `Location.workspaceID` before location-aware environment selection, then spawn only through the implicit-local process infrastructure. Construct a minimal allowlisted child environment from the launch snapshot, drain stdout and stderr concurrently, close process groups gracefully, and use bounded forced termination only for server-owned children. A location or config reload changes future eligibility without re-homing or silently closing an active harness launch.
  6. On shutdown or startup recovery, terminalize live-only requests, inspect containment, mark uncertain runs recovery-required, cancel stale interactions, and require an explicit recovery action before a fresh launch, per KTD4. A recovery may relaunch only after the original containment group is confirmed exited. `HarnessRecovery` remains outside native `SessionRestart` and owns its own pre-request boot sweep.
- **Patterns to follow:** `packages/core/src/mcp/stdio.ts`, `packages/core/src/persistent-pty/daemon.ts`, `packages/core/src/session/execution.ts`, and `packages/core/src/session/run-coordinator.ts`.
- **Test scenarios:**
  - One harness session rejects a second active run while a different session can run concurrently.
  - An interrupt targets only the registered child group and waits for a provider terminal or bounded forced-stop outcome.
  - A crash after dispatch intent but before acknowledgement marks the original run recovery-required and does not write the input again.
  - A crash while an approval is pending cancels that interaction and rejects its later response after a new process generation starts.
  - A native session continues through its existing `SessionExecution` behavior without seeing harness claims or recovery rules.
  - A wrong-kind Core call for prompt, move, remove, environment, or native inbox access fails before it can create a native execution claim or touch a harness child.
  - Loss after spawn but before coordinator registration, after an interaction observation but before durable delivery, after a reply admission but before provider acknowledgement, and after provider completion but before terminal persistence each leave a truthful recovery-required or terminal state.
  - Concurrent submit, interrupt, reply, and recovery requests from TUI and GUI settle one valid state, clean descendants, and create neither `Session.prompt` activity nor a native `Task`.
  - A provider exit with pending interactions cancels them truthfully, and a reconnect with a cursor gap rebuilds the pending interaction from the durable log.
  - A harness request with `Location.workspaceID` fails before `Environment` selection, provider probing, or process spawn.
  - A forced server loss leaves no owned descendant alive on supported Windows and POSIX containment implementations; recovery refuses to launch while containment status remains uncertain.
  - A controlled fake provider can observe its child environment and proves that an unrelated server secret is neither inherited nor persisted in diagnostics or replay.
- **Verification:** Focused Core tests demonstrate at-most-once local admission, no automatic replay, no dual session owner, no native claim or task for harness work, and no accidental termination of an unregistered process.

### U3. Implement the Version-Gated Codex Adapter

- **Goal:** Run Codex app-server as an owned server child and translate its supported protocol into the harness domain.
- **Requirements:** R4, R5, R7, R8, R9.
- **Dependencies:** U1, U2.
- **Files:** `packages/core/src/harness/providers/codex.ts`, `packages/core/src/harness/providers/index.ts`, `packages/core/test/{harness-codex.test.ts,harness-codex-live.test.ts}`, `packages/gui/src/integrations/harness/providers/codex/{codex.ts,codexLive.test.ts,codexProtocol.test.ts,codexQuestions.test.ts,codexApprovalUi.test.ts,codexCatalog.test.ts}`.
- **Approach:**
  1. Port only provider parsing and normalization from the GUI adapter into a Core-owned provider port; do not carry browser storage, Tauri IPC, or UI mutation callbacks across the boundary.
  2. Re-home the GUI's Codex parser, protocol, approval, and catalog fixtures into Core before U7 deletes their sources; keep only server-contract fixtures in GUI.
  3. Probe the installed binary, require the supported app-server initialization handshake, and persist its declared version/capabilities with the launch snapshot. Surface the experimental status rather than treating it as a transparent replacement for the removed MCP server.
  4. Map thread, turn, server-request, item, approval, worker, and terminal signals into the facts from U1. Preserve provider distinctions such as decline versus cancellation and authoritative completed item state.
  5. Bind replies to the active provider request and process generation. Use provider steering, interruption, catalog, compaction, or rewind only when the recorded capability says that exact build supports it.
- **Patterns to follow:** Codex behavior in `packages/gui/src/integrations/harness/providers/codex/` and the owned JSONL transport discipline in `packages/core/src/mcp/stdio.ts`.
- **Test scenarios:**
  - A supported Codex binary performs initialize, starts or resumes a recorded thread, and settles a turn from the provider terminal event.
  - An unsupported version, malformed frame, failed handshake, or unavailable binary produces an unavailable capability state without a GUI fallback.
  - A Codex approval and an unrelated resolved request cannot cross thread or process-generation boundaries.
  - Interrupting a nested provider worker records requested interruption separately from terminal settlement.
  - Codex history recovery uses a recorded thread and supported pagination rather than a latest-directory heuristic.
- **Verification:** Parser fixtures cover supported and failure framing; an opt-in real-binary test proves the version probe, app-server handshake, cancellation, and one controlled interaction against an authenticated local installation.

### U4. Implement the Version-Gated Claude Code Adapter

- **Goal:** Run Claude Code's supported programmatic stream/control protocol under the same server ownership boundary.
- **Requirements:** R4, R5, R7, R8, R9.
- **Dependencies:** U1, U2.
- **Files:** `packages/core/src/harness/providers/claude.ts`, `packages/core/test/{harness-claude.test.ts,harness-claude-live.test.ts}`, `packages/gui/src/integrations/harness/providers/claude/{claudeAdapter.ts,claudeLive.test.ts,claudeProtocol.test.ts}`.
- **Approach:**
  1. Port direct stream-JSON framing, control correlations, and normalized activity into the Core provider port rather than adopting the removed Claude V2 session API.
  2. Re-home the GUI's Claude framing and protocol fixtures into Core before U7 deletes their sources; keep only server-contract fixtures in GUI.
  3. Resolve `CLAUDE_CONFIG_DIR`, project transcript namespace, setting sources, permission mode, and profile inheritance explicitly from the server launch snapshot. Do not silently switch existing behavior to bare mode.
  4. Keep stdin open for provider control messages, correlate tool approvals and user questions, and record whether a response was accepted versus forwarded or acknowledged.
  5. Distinguish response completion, provider background work, process exit, cancellation, and terminal settlement. Project child agents as harness work using the provider's stable identifiers where available.
- **Patterns to follow:** `packages/gui/src/integrations/harness/providers/claude/`, `packages/gui/src/integrations/harness/core/child.ts`, and `packages/core/src/mcp/stdio.ts`.
- **Test scenarios:**
  - Split, combined, CRLF, malformed, and unknown stream frames leave the parser synchronized or surface a bounded error.
  - A matching control request accepts one approval or user answer, while a stale process generation cannot receive it.
  - A configured profile loads the intended settings source; an explicit bare configuration changes behavior only when selected.
  - A completed response with provider background work remains running until the adapter receives the correct terminal condition.
  - A provider child maps to a stable harness work record, not a Core task or child session.
- **Verification:** Fixture coverage proves protocol normalization and failure handling; an opt-in real-CLI lane verifies authentication failure, interactive permission flow, long-running cancellation, and descendant cleanup on every supported platform.

### U5. Publish the Shared Harness API and Reference TUI Surface

- **Goal:** Make the new server state and controls available through the typed public contract, then make the TUI consume that same contract.
- **Requirements:** R2, R5, R7, R9, R10, R11.
- **Dependencies:** U1, U2, U3, U4.
- **Files:** `packages/protocol/src/{api.ts,groups/harness.ts,groups/session.ts}`, `packages/server/src/{api.ts,handlers.ts,routes.ts,fetch.ts,process.ts,event-feed.ts,handlers/harness.ts,middleware/session-location.ts,options.ts}`, `packages/client/src/{promise,effect}/generated/`, `packages/client/src/solid/data.ts`, `packages/client/test/{harness.test.ts,contract-identity.test.ts,api.types.ts,solid-data.test.ts}`, `packages/server/test/{harness.test.ts,harness-authority.test.ts,event-feed.test.ts,fetch.test.ts}`, `packages/tui/src/{context/client.tsx,component/session-tree.tsx,component/settings/registry-server.ts,component/settings/page.tsx}`, `packages/tui/test/{component/session-tree.test.tsx,component/settings-tui.test.tsx,session-interrupt.test.tsx}`.
- **Approach:**
  1. Add server endpoints for capability/configuration discovery, harness session creation, run submission, allowed steering or interruption, interaction response, explicit recovery, and typed snapshot/detail/log reads, per KTD7. Capability/configuration discovery exposes redacted readiness only; it provides no client-owned provider login, credential, account-reset, executable-path, or environment mutation operation.
  2. Register the Harness execution and recovery nodes in the explicit server application graph. In both embedded and managed boot paths, sweep unfinished harness launches before accepting requests; route every session-targeted endpoint through the existing session-location boundary.
  3. Make snapshot-to-replay concrete: return a harness snapshot and durable log watermark from one ordered read; replay ordered, idempotently consumable `harness.*` facts aggregated by session strictly after it; return a fresh snapshot for an expired cursor; refetch/replay after reconnect or stream overflow. Define `initial-sync`, `stale-reconciling`, `fresh`, and `replay-failed` state in the client contract, and do not make the volatile event feed the sole source of truth.
  4. Return execution kind and a cross-kind activity representation in normal session lists so native and harness states cannot overwrite one another as idle during shared-client hydration.
  5. Enforce implicit-local location and existing authorization policy in handlers. Reject `Location.workspaceID`, unknown-session, wrong-kind, unsafe-input, native-only, and harness-only controls before state mutation; Core remains the authoritative second line of defense.
  6. Regenerate the client from `packages/client` after the Protocol or `HttpApi` change; do not edit generated surfaces directly.
  7. Add TUI selection, status, interaction, recovery, and server-settings rendering through `@supercode/client`, keeping the TUI as the reference implementation of server-backed behavior. Render controls from the typed lifecycle/capability/freshness action matrix so submit, interrupt, response, recovery, retry, and legacy-readonly behavior cannot drift from GUI.
- **Patterns to follow:** `packages/protocol/src/groups/persistent-pty.ts`, `packages/server/src/handlers/persistent-pty.ts`, `packages/protocol/src/groups/session.ts`, and `packages/tui/src/context/client.tsx`.
- **Test scenarios:**
  - A client lists a harness session with server-derived active and recovery status in the same project list as native sessions.
  - A valid interaction reply reaches only the matching harness run; an unauthorized or stale reply returns the documented error.
  - An API request cannot supply an arbitrary executable path, PID, credential, or raw profile environment.
  - Generated Promise and Effect clients expose the same harness operation names and schemas as the Protocol group.
  - TUI rendering distinguishes available, unavailable, waiting, recovery-required, and settled harness states from server data.
  - Snapshot, durable replay after a watermark, and a reconnect after a cursor gap rebuild the same transcript, interaction, work tree, and cross-kind activity state before live deltas resume.
  - Snapshot and watermark originate from one durable point; duplicate and reordered replay delivery is harmless, an expired cursor returns a fresh snapshot, and client mutation controls remain disabled until state is fresh.
  - A request with `Location.workspaceID` is rejected consistently by Protocol/Server/Core before environment or process selection.
  - TUI controls for unavailable, authentication-required, running, waiting, recovery-required, legacy-readonly, and replay-failed states match the shared action matrix.
  - Both managed and embedded server startup paths mark unfinished harness launches recovery-required without passing them to `SessionRestart`.
  - A controlled fake harness executable exercises a real server-process launch, interaction, cancellation, and cleanup without requiring vendor credentials.
  - Public API type tests and generated-client drift checks expose identical Promise and Effect contracts.
- **Verification:** Run `bun run generate` from `packages/client`, confirm generated-client and API type checks are clean, and prove boot wiring, authorization, snapshot/replay reconciliation, fake-harness lifecycle, and TUI behavior with focused package tests.

### U6. Move the GUI to Server Sessions and Server Settings

- **Goal:** Convert the desktop client from an external-harness owner into a generated-client consumer while retaining its project workspace and presentation strengths.
- **Requirements:** R2, R5, R7, R8, R9, R10, R12.
- **Dependencies:** U5.
- **Files:** `packages/gui/src/{app/App.tsx,main.tsx,app/model/appLifecycle.ts,app/model/harnessFlush.ts}`, `packages/gui/src/integrations/harness/`, `packages/gui/src/integrations/harness/core/{apply.ts,auth.ts,child.ts}`, `packages/gui/src/integrations/harness/providers/supercode/{supercodeAdapter.ts,supercodeTransport.ts}`, `packages/gui/src/features/sessions/{data/sessionStore.ts,model/session.ts,model/sessionRemoval.ts,model/projectProviders.ts,model/models.ts,ui/SessionPane.tsx}`, `packages/gui/src/features/providers/{model/providerBinaryPaths.ts,model/providerAccounts.ts}`, `packages/gui/src/features/settings/ui/SettingsView.tsx`, `packages/gui/src/app/shell/{Sidebar.tsx,UsageFooter.tsx}`, `packages/gui/src/features/sessions/{data/{sessionStore.test.ts,sessionStoreRestore.test.ts},model/{sessionRemoval.test.ts,projectProviders.test.ts},ui/{QuestionForm.test.ts,ModelPicker.test.ts}}`, `packages/gui/src/features/settings/ui/SettingsView.test.ts`, `packages/gui/src/integrations/harness/core/registry.test.ts`.
- **Approach:**
  1. Make the server session ID canonical for server-native harness conversations. Hydrate its atomic snapshot, durable replay, then live updates through `@supercode/client`; expose `initial-sync`, `stale-reconciling`, `fresh`, and `replay-failed` state, and render the shared action matrix rather than locally inferring mutable controls. Keep view-only transformations local, but remove every process, provider-callback, and resume-owner responsibility.
  2. Replace local harness creation, prompt, stop, approval, question, worker, and reconnect flows with shared session and harness API calls, per KTD7 and KTD8. A reconnect may retry the same idempotency key, but cannot create a second run or bypass a pending interaction. Refactor or replace the existing `providers/supercode` adapter and transport as a thin generated-client bridge only after its prompt, follow, interrupt, interaction, and session-binding parity is tested.
  3. Rework provider and model settings so project defaults, availability, binary state, profile references, policy, and capability snapshot come from the server config. First inventory each provider-facing GUI action (login/authentication, account/profile state, binary paths, usage/reset, title, branch, commit message, pull request, catalog, compaction, rewind, and side questions) and assign it to server-backed, presentation-only, or removed. In v1, client provider login, profile installation, account reset, and credential mutation are removed or hidden; the UI shows server-derived redacted readiness. Retain only cosmetic picker and layout preferences in local storage.
  4. Audit title, branch, commit-message, pull-request, catalog, compaction, rewind, and side-question paths. Route any retained Codex/Claude invocation through the server capability API or hide it when that capability is unavailable; no direct desktop invocation remains.
  5. Present existing local-only sessions as a clearly non-merging legacy archive. Opening or reconnecting one cannot create, bind, run, import, or recover a server harness process automatically.
- **Patterns to follow:** Existing Supercode client integration in `packages/gui/src/integrations/`, `packages/gui/src/app/model/appLifecycle.ts`, and the generated-client boundary documented in `packages/gui/README.md`.
- **Test scenarios:**
  - Opening the GUI after a server restart lists active harness sessions and recovery-required work from the server before subscribing for updates.
  - Closing and reopening the GUI during an approval shows the same pending request and does not create a second run.
  - A model picker shows server-reported availability and hides an unsupported capability rather than probing a local binary.
  - Authentication-required and misconfigured provider states display server-derived redacted guidance without exposing or starting a GUI provider login, account reset, profile install, or local credential mutation.
  - A legacy local session remains inspectable but cannot cause the server to import a profile, resume ID, or process implicitly.
  - A GUI action that used a one-shot harness call either uses the server API or reports its server capability as unavailable.
  - A snapshot/replay reconnect uses the same server session, interaction, and activity state as the TUI and cannot create a second provider run.
  - Opening or reconnecting a legacy GUI record cannot create or bind a server session, profile, resume ID, or process.
  - GUI controls for unavailable, authentication-required, waiting, recovery-required, legacy-readonly, and replay-failed state match the TUI's shared action matrix; mutations stay disabled until snapshot/replay is fresh.
  - The thin Supercode bridge preserves prompt, follow, interrupt, interaction, and session-binding behavior through the generated client before direct provider ownership code is deleted.
- **Verification:** Focused GUI tests prove reconnect, settings, and transcript behavior against a server fixture; the GUI import-boundary test still confirms it depends only on Schema, Protocol, and Client.

### U7. Remove GUI and Tauri Harness Ownership

- **Goal:** Delete the obsolete desktop process host, local runtime persistence, and adapter ownership after server parity is established.
- **Requirements:** R1, R5, R9, R10, R12.
- **Dependencies:** U6.
- **Files:** Direct-ownership modules identified by U6's inventory, expected to include `packages/gui/src/integrations/harness/core/{registry.ts,auth.ts,child.ts,apply.ts,types.ts,availability.ts}`, `packages/gui/src/integrations/harness/providers/{codex,claude}/`, `packages/gui/src-tauri/src/harness.rs`, `packages/gui/src-tauri/src/lib.rs`, `packages/gui/src/features/providers/{model/providerBinaryPaths.ts,model/providerAccounts.ts}`, `packages/gui/src/features/sessions/{model/projectProviders.ts,model/sessionRemoval.ts,data/sessionStore.ts}`, `packages/gui/src/{app/App.tsx,app/shell/UsageFooter.tsx,app/hooks/useIdleSessionDetach.ts}`, `packages/gui/test/{import-boundaries.test.ts,harness-server-boundary.test.ts}`, and `packages/gui/src-tauri/Cargo.toml`. Retain or replace `providers/supercode/{supercodeAdapter.ts,supercodeTransport.ts}` as the tested thin generated-client bridge from U6 rather than deleting it as a provider host.
- **Approach:**
  1. Remove direct child spawning, PID lifecycle, direct provider protocol ownership, provider-login/account-reset flows, profile-path mutation, local active-turn queues, direct usage/reset calls, and Tauri commands that only existed for Codex or Claude ownership. Preserve only the tested thin generated-client Supercode bridge; do not confuse that client transport with a provider host.
  2. Delete runtime-affecting local storage keys only after the U6 legacy-reader path can preserve historical UI data without using it for execution.
  3. Replace remaining imports with generated-client operations or presentation-only types, then reduce the harness seam to server-state rendering and the shared state/capability/control matrix.
  4. Add a purpose-built static boundary check, beyond the package import-boundary test, that fails if GUI JavaScript or Rust can invoke provider binaries, consume a direct provider transport, perform provider login/account/profile/credential/usage-reset ownership, or retain Tauri `harness_*` ownership commands.
- **Patterns to follow:** `packages/gui/test/import-boundaries.test.ts` and the divergence-ledger conventions in `packages/gui/UPSTREAM.md`.
- **Test scenarios:**
  - A repository scan and GUI boundary test fail when a Codex or Claude child-spawn transport is reintroduced under `packages/gui`.
  - GUI startup succeeds with no local provider binary configured when the server reports its own harness availability.
  - Removing a server-backed session sends only a server control request and does not call a Tauri provider-kill command.
  - Existing cosmetic storage survives the cleanup while runtime settings no longer influence a run.
  - Closing a server-backed session sends only the server control request and cannot invoke a desktop `harness_kill` or equivalent Tauri process command.
  - A repository scan fails if GUI code reintroduces direct Codex/Claude login, provider-account mutation, binary probing, credential/profile mutation, or usage-reset ownership; the allowed generated-client bridge remains covered by a positive parity test.
- **Verification:** GUI typecheck, web build, focused Vitest suite, and native Rust checks pass with the direct harness host removed.

### U8. Add Compatibility Gates, Real-CLI Coverage, and Operational Documentation

- **Goal:** Make provider drift, lifecycle regressions, and the server-first boundary observable before a release.
- **Requirements:** R1, R3, R6, R7, R9, R10, R11.
- **Dependencies:** U3, U4, U5, U6, U7.
- **Files:** `packages/core/test/{harness-live.test.ts,harness-recovery.test.ts}`, `packages/server/test/harness.test.ts`, `packages/gui/scripts/probe-supercode-server.ts`, `docs/{architecture.md,settings.md,skills.md}`, `packages/gui/{README.md,UPSTREAM.md}`.
- **Approach:**
  1. Keep deterministic parser and lifecycle fixtures as the default test path, including a controlled fake harness executable that proves real server process ownership, interaction, cancellation, containment cleanup after forced server loss, minimal-environment launch, and cleanup without vendor credentials.
  2. Add a credential-gated real-CLI lane with isolated scratch projects and provider homes to validate each supported version range after fixture coverage is already green.
  3. Record redacted diagnostics for server session, run, launch generation, provider identity, binary version, terminal reason, containment/exit outcome, and forced-cancel state. Prove diagnostics, child environment, durable facts, and replay never expose an unrelated server secret. Bound raw protocol and stderr retention.
  4. Document server-owned preconfigured credentials and redacted authentication state, minimal child environment, implicit-local-only placement, capability snapshots, recovery-required behavior, configuration precedence, legacy-session handling, snapshot/replay reconciliation, and the fact that a GUI disconnect never transfers ownership.
  5. Update the GUI provenance ledger to record removal of the retained direct adapters and the reason that server-native execution is now a Supercode divergence.
- **Patterns to follow:** `packages/gui/scripts/probe-supercode-server.ts`, `packages/core/test/session-interrupt.test.ts`, and `packages/gui/UPSTREAM.md`.
- **Test scenarios:**
  - Missing executable, unauthenticated startup, incompatible version, and handshake failure remain visible and do not start a fallback path.
  - Two harness sessions with different profiles run concurrently without cross-cancellation, cross-thread replies, or configuration leakage.
  - A client disconnect/reconnect, orderly server shutdown, crash/restart, missing provider transcript, and pending-interaction cancellation all produce the documented durable state.
  - A long-running shell child started by a provider exits after interrupt on supported Windows and POSIX environments.
  - A forced server crash cannot leave an owned provider descendant running; replacement launch waits for containment exit, and a fake provider cannot observe an unrelated server secret.
  - A remote-workspace harness request and every client-owned provider-login path are rejected or absent while configured server-local credential readiness remains observable.
  - The end-to-end GUI probe observes a server-created harness session and removes it without any desktop-owned child process.
  - The controlled fake-harness lane covers launch, interaction, cancellation, descendant cleanup, and snapshot-to-replay reconstruction without a configured vendor profile.
- **Verification:** Run focused package tests and the opt-in authenticated integration lane on supported platforms, then run the canonical repository gate before release documentation claims parity.

---

## Verification Contract

| Scope | Required verification | Completion signal |
| --- | --- | --- |
| U1–U2 | Focused Schema and Core tests from their package directories; Core typecheck | Durable projections, process ownership, crash windows, and stale interaction cases pass without changing native session behavior. |
| U3–U4 | Provider parser fixtures plus the credential-gated real-CLI lane | Each supported binary version proves handshake, one interaction, cancellation, and clean child-group exit. |
| U5 | `bun run generate` from `packages/client`; Protocol, Server, Client, and TUI focused tests and typechecks | Generated Client is fresh, handlers reject unsafe inputs, and TUI renders server-backed state. |
| U6–U7 | GUI focused Vitest suite, `bun run --cwd packages/gui typecheck`, `bun run --cwd packages/gui build`, and native Rust checks when Rust changes | GUI consumes only the public client path and cannot spawn or own retained provider binaries. |
| U8 | Server/GUI end-to-end probe with isolated profiles, then `bun run check` from the repository root | Compatibility evidence and documentation match the shipped server-first behavior. |

Focused U1-U2 verification includes atomic cursor semantics, implicit-local-only admission, minimal child environment, containment recovery, crash windows, and stale-interaction cases. U5 verification covers remote-workspace rejection plus the shared control/freshness matrix. U6-U7 verification proves the GUI preserves the tested thin Supercode bridge while direct process, login, credential, profile, usage-reset, and Tauri ownership are absent.

The real-CLI lane must be opt-in and must never run against an unspecified user profile. It uses temporary directories, explicit test credentials, bounded timeouts, and cleanup assertions. Fixture tests remain mandatory even where a provider binary is unavailable.

The public-contract lane includes generated-client drift and API type checks. The server/client reconciliation lane proves snapshot → durable replay → live updates and repeats that sequence after a cursor gap. The GUI removal lane uses a dedicated static scan for direct provider process, protocol, and Tauri harness ownership rather than relying only on package import boundaries.

---

## Definition of Done

- U1–U8 are complete with their stated focused tests and verification outcomes.
- A new Codex or Claude session can be created from the TUI and GUI through the same server contract, and both clients show the same active state, interaction, provider worker, and terminal outcome.
- Server restart behavior marks an uncertain run recovery-required and does not resend it without a deliberate operator action.
- The server owns and reaps only its registered contained local process groups; recovery does not launch while an old containment group might still be alive, and clients have no retained direct provider spawn, PID, login, or credential authority.
- Harness admission rejects remote workspace placement before environment or process selection, and a fake harness proves an unrelated server secret cannot reach a child, diagnostics, or replay.
- Supported provider versions and unavailable states are explicit, tested, and documented. Removed or unsupported vendor APIs are not used as hidden fallbacks.
- TUI and GUI render the same typed action and freshness matrix; neither permits a mutation from stale, replay-failed, authentication-required, or legacy-readonly state unless the server contract explicitly allows it.
- `bun run generate` has refreshed generated client code after every public contract change, and the canonical `bun run check` passes.
- GUI documentation and the provenance ledger describe the new boundary, and abandoned adapter/host code from the migration is removed rather than left behind.
