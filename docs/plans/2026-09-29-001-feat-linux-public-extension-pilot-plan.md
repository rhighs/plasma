---
title: Linux-First Public Extension Pilot Plan
type: feat
status: active
date: 2026-09-29
origin: docs/brainstorms/2026-09-29-extensible-performance-platform-requirements.md
---

# Linux-First Public Extension Pilot Plan

## Summary

Build the extension foundation separately from today's trusted in-process plugin system. Ship byte-bounded core live paths everywhere, then enable one Linux-only, no-direct-authority session-companion extension when a platform-enforced runtime passes hostile-fixture checks.

The Pilot deliberately supports one immutable, self-contained artifact format, one global local-user approval scope, one host-rendered pane, and one read-only broker operation. It does not build a marketplace, generic UI SDK, arbitrary npm dependency resolver, or a cross-platform sandbox.

---

## Problem Frame

Current plugins import and execute in the Core or TUI host process, where they receive mutable registries, raw renderer access, Client, reactive data, and keymaps. That trusted-native surface cannot provide the public tier's resource, permission, or lifecycle guarantees. Existing SSE and PTY paths also have entry-count or unbounded queues, so a public worker must not be added before those paths gain byte-aware limits and recovery behavior.

---

## Requirements

- **R1–R7:** Keep data-only, local automation, constrained-public, and trusted-native tiers distinct; verify immutable public artifacts before explicit local enablement and retain appropriate audit/status data.
- **R8–R9:** Run public code only behind a Linux provider that can enforce authority, resource, and process-tree controls; expose only a closed broker, never Client or generic RPC.
- **R10–R15:** Prove one bounded, host-rendered session companion with deterministic focus, viewport, session-switch, state, generation, and teardown behavior.
- **R16–R19:** Bound and instrument live core paths before the Pilot; attribute host-owned resources and make overflow, failure, quarantine, and recovery visible.
- **R20–R22:** Validate the restricted SDK with a reference artifact and independently authored bundle while retaining current plugins and automation as legacy tiers.

**Origin actors:** A1 (power user), A2 (extension author), A3 (host), A4 (local user), A5 (maintainer).

**Origin flows:** F1 (inspect and enable), F2 (open companion), F3 (refresh after invalidation), F4 (bound unhealthy work), F5 (migrate trusted native).

**Origin acceptance examples:** AE1–AE7, especially no-code intake, generation fencing, resize/session safety, byte/rate limits, teardown/audit retention, and independent-author lifecycle.

---

## Scope Boundaries

### Deferred for later

- Marketplace browsing, hosted registry policy, ranking, reviews, and automatic discovery UX.
- Windows and macOS constrained-public runtime providers, a portable WASM ABI, and arbitrary TypeScript/npm public artifacts.
- Direct public network, process, filesystem, credential, or persistent-storage capabilities.
- Arbitrary routes, slots, layout trees, theme-role registration, tools, workflows, agents, provider transports, and integrations.
- Promotion of raw renderer/store access, global input interception, arbitrary tree mutation, slot replacement, subtree suppression, or session-request mutation.

### Outside Supercode's product identity

- An unrestricted in-process scripting environment that inherits host authority or can block input, rendering, and teardown.
- Treating a process boundary, manifest parse, enabled artifact, or unit test as proof of resource containment.

### Deferred to Follow-Up Work

- Project-scoped/admin approval, partial capability grants, remote revocation metadata, publisher signing, and multiple package sources.
- Arbitrary dependency graphs and package-manager install/update behavior; the Pilot accepts a self-contained artifact only.
- Automatic retry/backoff policy beyond the Pilot's manual recovery model.

---

## Context & Research

### Relevant Code and Patterns

- `packages/core/src/config/plugin/source.ts`, `packages/core/src/plugin/module.ts`, and `packages/core/src/plugin/supervisor.ts` are useful lifecycle and last-good-generation mechanics, but load/import current plugins before validating their shape. Keep them in the trusted-native path.
- `packages/plugin/src/tui/context.ts` and `packages/tui/src/plugin/api.tsx` expose renderer, Client, slots, routes, and keymaps directly. They are explicitly not the constrained-public SDK.
- `packages/server/src/event-feed.ts` isolates slow subscribers but limits event count rather than bytes. `packages/server/src/handlers/pty.ts` and `packages/server/src/handlers/persistent-pty.ts` use unbounded outbound queues.
- `packages/client/src/solid/data.ts` provides serial invalidation/coalescing and bounded transcript windows; reuse those mechanics, not its unbounded assumptions, for snapshot refresh.
- `packages/tui/src/context/panel.tsx` and `packages/tui/src/component/session-frame.tsx` provide panel presentation and focus mechanics, but a dedicated host companion must own session rebinding and unavailable-state behavior.
- `packages/protocol/src/api.ts`, `packages/server/src/api.ts`, and `packages/client/script/build.ts` define the Protocol → Server → generated Client path. Public API changes require `bun run generate` from `packages/client`.
- `packages/core/src/database/schema.sql.ts` and `packages/core/src/database/migration/` are the storage/migration boundary for artifact, approval, audit, and status state.

### Institutional Learnings

- `docs/solutions/` is absent. The direct research brief at `supercode-extensibility-performance-research/report.md` is useful rationale but labels much of its strategy as low-confidence synthesis; each claim becomes a measurable gate in this plan.
- `specs/v2/event-stream-architecture.md` establishes the useful existing rule that one slow subscriber must not block healthy consumers. Preserve that isolation while adding byte accounting and resynchronization.
- `specs/v2/catalog-config-plugin-lifecycle.md` is historical, but its scoped disposal, explicit replay order, and activation coalescing are reusable host-side lessons.

### External References

- Bun subprocess/cgroup limitations: <https://bun.com/docs/runtime/child-process>
- Bun Workers are not a public-code boundary: <https://bun.com/docs/runtime/workers>
- Linux cgroup v2 process-tree and resource controls: <https://docs.kernel.org/admin-guide/cgroup-v2.html>
- Landlock limitations and filesystem controls: <https://docs.kernel.org/userspace-api/landlock.html>
- Wasmtime's capability and resource-boundary caveats: <https://docs.wasmtime.dev/security.html>
- OCI descriptor digest/size pattern: <https://github.com/opencontainers/image-spec/blob/main/descriptor.md>
- TUF package metadata and rollback protections: <https://theupdateframework.github.io/specification/latest/>

---

## Key Technical Decisions

- **Linux-first, fail-closed public execution:** Foundation behavior is cross-platform. The constrained-public Pilot is available only when a Linux provider proves cgroup v2 resource/tree controls plus a no-direct-authority launch boundary. Other targets expose data-only and trusted-native tiers but no public executable activation.
- **One self-contained Pilot artifact:** support one immutable bundle containing a side-effect-free manifest and one statically imported prebuilt entrypoint. It has no executable dependency graph, lifecycle script, runtime download, native addon, or dynamic import. Its canonical closure is therefore the manifest and entrypoint descriptors, each with media type, byte length, and digest.
- **Global local-user enablement only:** the current local user is the Pilot approver. Approval binds the closure, fixed public API/runtime policy, and global scope. A changed closure stages as unenabled while the previously approved closure remains active; rollback may reuse the exact prior approval.
- **Zero direct capabilities in the Pilot:** the public process has no direct filesystem, network, process, credential, or persistent-storage capability. It receives only a generation-bound broker request for a fixed read-only session-context snapshot. The host holds Client, credentials, session/location selection, and all permission authority.
- **Small reference value:** the companion renders a sanitized session-health summary—title, running/idle/outcome state, selected agent/model, and aggregate usage fields—from a host-defined snapshot. Its one contextual command opens the companion for the selected session. It never receives messages, attachments, workspace paths/content, permission state, or arbitrary session IDs.
- **Manual recovery:** resource/protocol violations quarantine the closure; transient read failures are visible and require an explicit user retry. No automatic worker restart, exponential-retry system, or retained hidden worker is part of the Pilot.
- **Fixed host UI model:** the public process can emit only a bounded companion state/action union. The host owns layout, row virtualization, focus, key arbitration, text escaping, terminal rendering, resize behavior, and status announcements.
- **Separate legacy path:** do not tighten or repurpose `@supercode/plugin`, `PluginModule`, generic plugin RPC, slot replacement, or in-process TUI APIs. Classify and display them as trusted-native/effectful-local instead.

---

## Open Questions

### Resolved During Planning

- **Public runtime target:** Linux-first, with constrained-public activation unavailable until the provider passes its hostile-fixture gate. This follows the user's selected direction and avoids false cross-platform containment claims.
- **Pilot snapshot and command:** a read-only session-health snapshot and contextual open-companion command provide the narrow proof without workspace, network, or permission authority.
- **Artifact and update semantics:** one self-contained immutable bundle; a changed candidate stages unenabled while the exact approved version remains active.
- **Approval behavior:** global local-user enablement, no partial grants, and no project-scoped policy in the Pilot.

### Deferred to Implementation

- **Numeric resource budgets:** Foundation records pinned measurements first, then writes the concrete per-channel and per-process values into the benchmark policy before Pilot enablement.
- **Linux launcher packaging:** choose the smallest native-helper packaging only after proving cgroup delegation, authority restriction, and hostile-fixture coverage. Do not substitute a Bun Worker or ordinary subprocess if the proof fails.
- **Audit retention value and option migration version:** define these as named host policy values with migration tests; do not make them unbounded or extension-controlled.

---

## Output Structure

    packages/
      schema/src/public-extension.ts
      protocol/src/groups/public-extension.ts
      core/src/public-extension/
        artifact.ts
        approval.ts
        runtime.ts
        snapshot.ts
      public-extension/src/index.ts
      tui/src/
        context/public-extension.tsx
        component/public-extension-companion.tsx

This is a scope map rather than a mandated implementation layout. The Linux launch-helper location remains conditional on the runtime feasibility gate.

---

## High-Level Technical Design

> *This illustrates the intended approach and is directional guidance for review, not implementation specification. The implementing agent should treat it as context, not code to reproduce.*

```mermaid
flowchart LR
  A[Immutable pilot bundle] --> B[Bounded verifier]
  B --> C[Artifact and approval catalog]
  C --> D{Linux runtime provider available?}
  D -- no --> E[Show unavailable; never execute]
  D -- yes --> F[Per-generation supervised process]
  G[Trusted TUI host] --> H[Host-only Client snapshot read]
  H --> I[Closed broker with lease]
  I --> F
  F --> J[Bounded companion state]
  J --> G
  F --> K[Limit, revoke, close, or failure]
  K --> L[Kill or quarantine generation]
```

The artifact process identifies itself only through the host-created IPC connection and current generation lease. It cannot name a location, session, endpoint, capability, or action outside the fixed Pilot contract.

---

## Implementation Units

### U1. Establish byte-bounded Foundation paths and benchmark gates

**Goal:** Replace the highest-risk count-only or unbounded live paths with explicit byte/rate/loss/recovery policy, owner-tagged high-water data, and pinned performance evidence before public workers exist.

**Requirements:** R16–R19; F3, F4; AE4, AE5.

**Dependencies:** None.

**Files:**
- Create: `packages/util/src/byte-queue.ts`
- Create: `packages/util/src/byte-queue.test.ts`
- Modify: `packages/server/src/event-feed.ts`
- Modify: `packages/server/src/handlers/pty.ts`
- Modify: `packages/server/src/handlers/persistent-pty.ts`
- Modify: `packages/core/src/session/prompt.ts`
- Modify: `packages/client/src/solid/data.ts`
- Modify: `packages/tui/src/component/terminal-pane.tsx`
- Modify: `packages/tui/src/component/prompt/local-attachment.ts`
- Modify: `packages/server/test/event-feed.test.ts`
- Modify: `packages/server/test/pty-socket.test.ts`
- Modify: `packages/server/test/persistent-pty.test.ts`
- Modify: `packages/client/test/solid-window.test.ts`
- Modify: `packages/tui/test/prompt/local-attachment.test.ts`
- Modify: `packages/tui/test/render-budget.test.tsx`
- Modify: `docs/benchmarks.md`

**Approach:**
- Define one reusable byte-accounted queue primitive with explicit producer outcomes instead of applying entry-count queues to byte-heavy channels.
- Preserve independent SSE subscriber failure while bounding cumulative encoded bytes and requiring reconnect/snapshot recovery on overflow.
- Give normal and persistent PTY writers bounded rolling output, backpressure where possible, and a visible truncation/gap behavior rather than retained unbounded frames.
- Enforce aggregate prompt attachment raw/wire/decode admission before expansion, and add byte budgets to cached client/core projections rather than relying on item counts alone.
- Record per-channel bytes, high-water marks, producer outcome, owner/subsystem, and recovery reason. Pin the benchmark environment and workload before setting Pilot limits.

**Patterns to follow:**
- `packages/server/src/event-feed.ts` for independent subscriber ownership.
- `packages/core/src/mcp/stdio.ts` for bounded outgoing queues.
- `packages/tui/test/render-budget.test.tsx` and `docs/benchmarks.md` for existing performance evidence.

**Test scenarios:**
- **Covers AE5.** A slow SSE consumer exceeds its byte budget while a healthy subscriber continues; the slow consumer receives the documented overflow/reconnect result.
- **Covers AE5.** Normal and persistent PTY output exceed their rolling budgets; retained output stays bounded and the UI exposes the documented gap instead of growing a queue indefinitely.
- **Covers AE5.** Multiple individually valid attachments exceed the aggregate raw/wire budget before decode; admission rejects the prompt with a clear reason.
- **Edge case:** A large cached projection is evicted and reloaded without deleting durable state.
- **Integration:** The pinned streaming/scrolling workload reports p50/p95 interaction, queue high-water marks, and process RSS/heap without a regression beyond the adopted Foundation gate.

**Verification:**
- Every Foundation channel has a documented byte/rate/loss/recovery rule and an overflow test.
- No public executable runtime is enabled until the pinned results establish the initial policy values.

### U2. Add a separate verified-artifact, approval, and audit catalog

**Goal:** Create constrained-public artifact state without changing legacy plugin discovery or importing unapproved code.

**Requirements:** R1–R7, R15, R21–R22; F1, F4, F5; AE1, AE6, AE7.

**Dependencies:** U1.

**Files:**
- Create: `packages/schema/src/public-extension.ts`
- Create: `packages/core/src/config/public-extension.ts`
- Create: `packages/core/src/public-extension/artifact.ts`
- Create: `packages/core/src/public-extension/approval.ts`
- Create: `packages/core/src/public-extension/catalog.ts`
- Create: `packages/core/src/database/migration/<timestamp>_public_extension_catalog.ts`
- Modify: `packages/core/src/database/schema.sql.ts`
- Modify: `packages/core/src/database/migration.gen.ts`
- Modify: `packages/core/src/config.ts`
- Modify: `packages/core/test/plugin.test.ts`
- Create: `packages/core/test/public-extension-artifact.test.ts`
- Create: `packages/core/test/public-extension-approval.test.ts`

**Approach:**
- Keep browser-safe manifest, closure descriptor, catalog/status, approval, grant, and audit values in the new Schema leaf module; keep verification, storage, and lifecycle services in Core.
- Introduce a separate public-extension config/source path. Existing `plugins` discovery, `PluginModule`, `PluginSupervisor`, and `@supercode/plugin` remain trusted-native and retain their current behavior.
- Accept only the Pilot's self-contained bundle. Stream and bound intake, reject path escapes, symlinks, lifecycle scripts, install-time execution, oversized/too-many files, and imports outside the one verified entrypoint.
- Persist artifact verification, global local-user enablement, staged update, current approved closure, status, quarantine, and stripped audit records independently of `Plugin.Info`'s active/failed state.
- Keep the prior approved closure active while an updated closure waits for inspection/enablement. Delete extension-owned options/cache on uninstall while retaining only the bounded stripped audit record.

**Execution note:** Start with zero-runtime-execution characterization tests; this unit is the trust boundary for all later work.

**Patterns to follow:**
- `packages/core/src/plugin/module.ts` demonstrates the unsafe post-import validation behavior this path must avoid.
- `packages/util/src/npm.ts` provides staged no-script installation mechanics, but not the Pilot's closure verification contract.
- Existing migrations under `packages/core/src/database/migration/` define the repository's persistence convention.

**Test scenarios:**
- **Covers AE1.** Invalid manifest, duplicate contribution ID, API mismatch, path escape, symlink, archive limit, and disallowed import all return inspectable failure status without evaluating the entrypoint.
- **Covers AE1.** A closure changed after inspection is reverified and cannot use prior enablement at launch.
- **Covers AE2.** A changed candidate stages as unenabled while the exact approved closure remains active; exact rollback reuses only its matching global approval.
- **Covers AE6.** Uninstall removes options/cache/current status but retains only the stripped bounded audit record.
- **Error path:** A project-local candidate is discoverable and inspectable but never auto-enabled.

**Verification:**
- An unverified or unenabled bundle cannot reach an import, runtime launch, broker connection, or legacy plugin host.
- The catalog can distinguish verification, enablement/grant, runtime/quarantine, and presentation state.

### U3. Implement the Linux fail-closed runtime provider and restricted SDK

**Goal:** Prove a per-generation Linux execution boundary before allowing the constrained-public artifact to run.

**Requirements:** R5–R9, R14, R16–R19; F4; AE2, AE5.

**Dependencies:** U1, U2.

**Files:**
- Create: `packages/public-extension/package.json`
- Create: `packages/public-extension/src/index.ts`
- Create: `packages/core/src/public-extension/runtime.ts`
- Create: `packages/core/src/public-extension/runtime/linux.ts`
- Create: `packages/core/test/public-extension-runtime.test.ts`
- Create: `packages/core/test/fixtures/public-extension-hostile/`
- Create: `script/smoke/public-extension-runtime-linux.sh`
- Modify: `packages/core/package.json`
- Modify: `docs/benchmarks.md`

**Approach:**
- Define a host-local `PublicRuntimeProvider` interface with an explicit availability probe. It reports unavailable unless the Linux environment can establish the required cgroup v2, process-tree kill, authority restriction, and broker limits before extension code runs.
- Run one supervised process per visible activation/generation. Launch with an explicit minimal environment, no ambient credentials or inherited file descriptors, no direct network/process/filesystem capability, byte-capped IPC, and an abortable watchdog. Closing, revoking, quarantining, or timing out a pane terminates that generation and its descendants.
- Put only public schemas and IPC-facing types in `@supercode/public-extension`. Do not depend on `@supercode/plugin`, Client, Core, renderer, Solid, or raw host services.
- Treat the native Linux launcher/helper as a feasibility-gated implementation detail. If cgroup delegation or the required authority restrictions cannot be proved, surface `unavailable` and stop; do not fall back to a Bun Worker, ordinary Bun subprocess, or in-process execution.

**Execution note:** Run hostile integration fixtures before wiring the provider into any user-visible enablement path.

**Patterns to follow:**
- `packages/util/src/process.ts` and current subprocess usage for host-side process management only.
- Bun's documented Linux cgroup attachment, not Bun Workers, as the process-launch mechanism.

**Test scenarios:**
- **Covers AE2.** Revocation, disablement, update, and timeout during a broker request kill or fence the generation; a late IPC message cannot register or render.
- **Covers AE5.** CPU spin, memory growth, IPC flood, output flood, child-process flood, and ignored graceful termination hit the provider's enforced limit and leave no surviving generation descendants.
- **Security:** The fixture cannot read ungranted host files, inherit credentials/environment, use direct network, or invoke a process capability.
- **Error path:** A Linux host without the required provider prerequisites reports public execution unavailable while legacy/native behavior remains unchanged.

**Verification:**
- The Pilot cannot execute public code unless hostile fixtures prove the required boundary on the target Linux host.
- Unsupported macOS/Windows environments fail closed and never offer a misleading enable action.

### U4. Add the closed session-health snapshot and broker contract

**Goal:** Give the host one typed, minimized read operation and give the public process one fixed way to request it without exposing Client or arbitrary IDs.

**Requirements:** R6, R9, R10, R13, R17–R18, R20; F2, F3; AE2, AE4.

**Dependencies:** U2, U3.

**Files:**
- Modify: `packages/schema/src/public-extension.ts`
- Create: `packages/protocol/src/groups/public-extension.ts`
- Modify: `packages/protocol/src/api.ts`
- Modify: `packages/protocol/src/client.ts`
- Create: `packages/server/src/handlers/public-extension.ts`
- Modify: `packages/server/src/api.ts`
- Create: `packages/core/src/public-extension/snapshot.ts`
- Modify: `packages/client/script/build.ts`
- Modify: generated Client surfaces under `packages/client/src/` through generation only
- Create: `packages/server/test/public-extension.test.ts`
- Create: `packages/client/test/public-extension.test.ts`

**Approach:**
- Define a small versioned session-health snapshot: sanitized title, running/idle/outcome state, selected agent/model, and aggregate usage. Exclude transcript content, attachments, workspace paths/content, credentials, permission state, and caller-selected session/location IDs.
- The trusted TUI host resolves the selected session/location with generated Client, binds it to the current lease, and supplies it through the closed broker. The public process can request only that lease-bound snapshot and cannot select an endpoint, session, location, or arbitrary RPC method.
- Define bounded broker envelopes and companion state/action schemas before JSON parsing; validate byte size, UTF-8, unique object keys, strings, rows, actions, nesting, rate, and generation before host admission. Escape all displayed text as data.
- Register the typed server route through Protocol and Server, then run `bun run generate` from `packages/client`; never edit generated client files directly.

**Patterns to follow:**
- `packages/protocol/src/groups/session.ts` for typed session routes.
- `packages/protocol/src/api.ts` and `packages/client/script/build.ts` for generated Client registration.
- `packages/client/src/solid/data.ts` for latest/current invalidation and stale-result handling.

**Test scenarios:**
- **Covers AE4.** Reconnect, overflow, visibility change, or invalidation coalesces to one current snapshot; old generation/version responses are discarded.
- **Security:** The public process cannot request a different session/location, permission endpoint, generic RPC method, workspace data, or credential.
- **Boundary:** Oversized, duplicate-key, over-deep, over-rate, or invalid companion models are rejected or degraded before host render work.
- **Integration:** A Protocol change generates matching Promise and Effect Client methods and the TUI consumes only the generated Client surface.

**Verification:**
- The only Pilot public data path is the lease-bound session-health snapshot.
- All broker and displayed-state inputs are bounded and generation-fenced at their owning boundary.

### U5. Build the host-owned companion controller and TUI behavior

**Goal:** Render the fixed public state model with predictable focus, keybinding, session, viewport, accessibility, and cleanup behavior.

**Requirements:** R4, R10–R15, R19–R20; F2, F3, F4; AE3, AE4, AE6.

**Dependencies:** U3, U4.

**Files:**
- Create: `packages/tui/src/context/public-extension.tsx`
- Create: `packages/tui/src/component/public-extension-companion.tsx`
- Modify: `packages/tui/src/context/panel.tsx`
- Modify: `packages/tui/src/component/session-frame.tsx`
- Modify: `packages/tui/src/context/keymap.tsx`
- Modify: `packages/tui/src/feature-plugins/system/plugins.tsx`
- Create: `packages/tui/test/public-extension-companion.test.tsx`
- Modify: `packages/tui/test/panel.test.ts`
- Modify: `packages/tui/test/keymap.test.tsx`

**Approach:**
- Add a dedicated host companion controller rather than mount public output through `PanelHost`, slots, routes, JSX, or the current plugin context. Reuse panel layout/focus mechanics only where they match the new contract.
- Keep one selected public companion. Opening its contextual command focuses it; closing, failure, disablement, revocation, or an unusable viewport aborts the generation, unmounts it, and returns focus to composer or the previous valid host target.
- Implement the published side-pane → fullscreen → unavailable transitions. A session switch clears prior content before beginning the new lease; an unsupported viewport does not auto-reopen or steal focus when it later grows.
- Enforce binding precedence and explicit reassignment through the host keymap. Preserve composer/modal typing before extension defaults and make unavailable/conflict status discoverable.
- Render all loading, ready, empty, stale/partial, blocked, retryable failure, quarantined, and unavailable states with semantic theme roles, non-color labels, keyboard actions, and persistent no-focus-steal diagnostics.

**Patterns to follow:**
- `packages/tui/src/context/panel.tsx` and `packages/tui/src/component/session-frame.tsx` for current split/fullscreen/focus mechanics.
- `packages/tui/src/context/keymap.tsx` for host command layering.
- Repository theme-token guidance in `AGENTS.md`; extend the theme contract only if the fixed companion lacks a necessary semantic role.

**Test scenarios:**
- **Covers AE3.** Side-pane/fullscreen/unavailable viewport transitions preserve or return focus exactly as specified and never create a competing runtime request.
- **Covers AE3 and AE4.** Session A → B during loading, ready, stale, and delayed response clears A immediately; late A updates cannot render as B.
- **Covers AE4.** Same-session last-good data is visibly stale/partial after reconnect/overflow; blocked and quarantined states expose only valid host-owned actions.
- **Covers AE3.** Modal/composer input, reserved bindings, user reassignment, host contextual commands, and extension defaults yield one effective binding without consuming typed text.
- **Accessibility:** Light, dark, and reduced-color themes preserve state distinction; async updates are reachable through status without moving focus.

**Verification:**
- The host, not public code, owns every renderable, focus transition, key resolution, and recovery action.
- Closing or hiding the pane leaves no worker, listener, timer, cache, queue, or stale generation active.

### U6. Prove the reference artifact and minimal public-beta lifecycle

**Goal:** Exercise the constrained contract end to end with a reference bundle, inspect/enable/update/rollback UX, diagnostics, and an independently authored beta bundle.

**Requirements:** R1–R7, R15–R22; F1–F5; AE1–AE7.

**Dependencies:** U1–U5.

**Files:**
- Create: `packages/core/test/fixtures/public-extension-reference/`
- Create: `packages/core/test/fixtures/public-extension-independent/`
- Create: `packages/cli/src/commands/handlers/public-extension/install.ts`
- Create: `packages/cli/src/commands/handlers/public-extension/inspect.ts`
- Create: `packages/cli/src/commands/handlers/public-extension/enable.ts`
- Create: `packages/cli/src/commands/handlers/public-extension/lifecycle.ts`
- Modify: `packages/cli/src/commands/commands.ts`
- Modify: `packages/tui/src/feature-plugins/system/plugins.tsx`
- Modify: `packages/tui/src/component/dialog-debug.tsx`
- Create: `packages/core/test/public-extension-lifecycle.test.ts`
- Create: `docs/public-extensions/linux-pilot.md`
- Modify: `docs/benchmarks.md`

**Approach:**
- Keep the existing plugin CLI and UI intact. Add a minimal public-extension lifecycle surface for bundle install, inspect, explicit enablement, disable, staged update, exact rollback, uninstall, status, and copied diagnostics.
- Ship the reference bundle as a test fixture using only `@supercode/public-extension`; require a separately authored fixture/package to use the documented external workflow without private imports.
- Show artifact verification, enablement, runtime/quarantine, and pane status independently. Show trusted-native/effectful-local entries as classified legacy tiers rather than silently presenting them as public-compatible.
- Document Linux prerequisites, fail-closed availability, zero direct capabilities, artifact format, no marketplace behavior, safe update/rollback semantics, audit retention boundary, and manual recovery.

**Patterns to follow:**
- `packages/cli/src/commands/handlers/plugin/` for CLI command shape, while keeping its legacy semantics separate.
- `packages/tui/src/feature-plugins/system/plugins.tsx` and `packages/tui/src/component/dialog-debug.tsx` for status/detail/copy-diagnostics UX.
- `packages/core/test/plugin.test.ts` and `packages/core/test/plugin-failure.test.ts` for lifecycle fixtures and last-good behavior.

**Test scenarios:**
- **Covers AE7.** An independently authored bundle installs, inspects, enables, opens, updates, pins, rolls back, disables, uninstalls, and diagnoses using only public documentation and imports.
- **Covers AE2 and AE6.** Disable/update/revoke/uninstall during active work fences late results, removes every live resource, removes current status, and retains only permitted audit data.
- **Covers AE5.** The full pinned workload measures activation, keypress-to-paint, stream-to-paint while scrolling, session switch, resize, queue high-water, process RSS/heap, and recovery with the reference bundle enabled.
- **Error path:** An unavailable Linux runtime, invalid bundle, or quarantined closure remains inspectable but cannot execute.

**Verification:**
- A reference and independently authored bundle prove the same restricted contract.
- Current trusted-native plugins continue to work unchanged and are never presented as constrained-public extensions.

---

## System-Wide Impact

- **Interaction graph:** TUI companion controller → generated Client → typed Server route → Core snapshot service; separately, verified artifact catalog → Linux runtime provider → closed broker → bounded state admission → TUI controller.
- **Error propagation:** Intake errors remain inspectable without evaluation; runtime/broker limits become generation-quarantine status; volatile transport overflow triggers snapshot recovery; native revocation remains restart-required.
- **State lifecycle risks:** Artifact verification, enablement/grant, runtime generation, and pane/request state stay separate. No late result may cross a generation boundary; hidden panes own no retained runtime.
- **API surface parity:** The TUI uses Client only. Protocol changes regenerate Client. The public SDK contains serializable IPC types only, not Core/Server/TUI objects.
- **Integration coverage:** Hostile runtime tests, slow-consumer tests, session-switch/resize races, and independent-author lifecycle tests prove behavior that unit mocks cannot.
- **Unchanged invariants:** Existing `@supercode/plugin` behavior, legacy package discovery, raw TUI slots, and native hooks remain supported trusted paths; no public API promises are retroactively applied to them.

---

## Risks & Dependencies

| Risk | Mitigation |
|---|---|
| Linux cannot prove cgroup delegation and authority restriction on the target host | Public executable activation stays unavailable; Foundation and trusted-native behavior still ship. |
| A normal subprocess is mistaken for a sandbox | Require hostile-fixture evidence before enablement and reject Worker/in-process fallbacks. |
| Byte limits discard data with incompatible semantics | Apply the documented per-channel matrix: snapshot refresh for volatile streams, visible gap for terminal output, admission rejection for actions/attachments, eviction for caches. |
| Legacy plugin behavior regresses | Build a parallel catalog/runtime; characterize existing plugin tests before touching only shared display/config seams. |
| Package intake consumes unbounded CPU or memory | Accept one small static bundle format, stream and cap input, reject scripts/imports, and isolate extraction. |
| Fixed companion state becomes a rendering DoS vector | Enforce bytes, structure, rate, coalescing, and host-owned rendering before layout. |
| User loses work during an update | Stage a changed closure unenabled and retain the approved active closure until explicit switch or exact rollback. |

---

## Documentation / Operational Notes

- Add a Linux Pilot guide with provider prerequisites, exact unavailable behavior, artifact authoring rules, no-direct-authority limitations, enable/update/rollback workflow, diagnostics, and manual recovery.
- Document the Foundation channel matrix and pinned benchmark workload in `docs/benchmarks.md` before public executable activation.
- Keep runtime availability and failure status in the TUI/CLI discoverable; never conceal a missing provider behind a generic plugin error.
- Treat runtime hostile-fixture results and the independent-author lifecycle as release evidence, not optional documentation examples.

---

## Sources & References

- **Origin document:** [Extensible, Responsive, and Memory-Bounded Supercode](../brainstorms/2026-09-29-extensible-performance-platform-requirements.md)
- Current plugin loader: `packages/core/src/plugin/module.ts`
- Current TUI plugin authority: `packages/tui/src/plugin/api.tsx`
- Event-feed behavior: `packages/server/src/event-feed.ts`
- Current panel behavior: `packages/tui/src/context/panel.tsx`
- Client generation: `packages/client/script/build.ts`
- Runtime evidence: <https://bun.com/docs/runtime/child-process>, <https://docs.kernel.org/admin-guide/cgroup-v2.html>, <https://docs.wasmtime.dev/security.html>
