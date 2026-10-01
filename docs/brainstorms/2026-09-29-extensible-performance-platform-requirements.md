---
date: 2026-09-29
topic: extensible-performance-platform
status: proposed
---

# Extensible, Responsive, and Memory-Bounded Supercode

## Decision

Supercode will build a host-owned extension platform, but it will not publish a general in-process TUI SDK. The first public executable slice will use a serialized, host-rendered contribution contract behind a supervised runtime and a host capability broker. Existing direct renderer and host-object access remains a separately approved, trusted experimental path.

The first release is not a broad ecosystem API. It first bounds the core live paths that already threaten responsiveness and retained memory, then proves one narrow session-companion extension. New surfaces become stable one at a time only after they meet the same compatibility, interaction, security, lifecycle, and resource gates.

This document describes planned behavior. It does not claim that the current plugin implementation already provides these guarantees.

---

## Why This Boundary Is Necessary

Supercode already has powerful plugin entry points, semantic TUI slots, panels, routes, keymaps, storage, and typed client/server mechanisms. Today, executable plugins can also run in host processes and receive direct TUI or host objects. That is useful for trusted internal work, but it cannot provide a public guarantee that a synchronous loop, allocation spike, timer, or raw renderer mutation will not delay typing, painting, streaming, or teardown.

Independently, slow consumers can turn streamed events, terminal output, attachments, and cached projections into retained work. A public extension platform must not compound those existing paths before their limits, measurement, and recovery behavior are defined.

```mermaid
flowchart TB
  A[Read side-effect-free manifest] --> B[Validate artifact, API, and requested authority]
  B --> C[User or administrator enables an exact artifact closure]
  C --> D[Host admits a bounded contribution]
  D --> E[Supervised extension exchanges serialized messages]
  E --> F[Host renders, schedules, and arbitrates input]
  E --> G[Limit, failure, disablement, or revocation]
  G --> H[Abort generation, reclaim resources, and expose recovery]
```

---

## Platform Tiers

The tiers make authority and compatibility explicit. A lower tier does not silently inherit access from a higher one.

| Tier | Intended use | Public contract | Authority and guarantees |
|---|---|---|---|
| Data-only declarative contribution | Theme JSON and other text/config assets that cannot cause host work | Existing data-only schemas remain lightweight and versioned by their own formats. They join the effective-extension inventory but do not need an executable-plugin manifest. | No extension runtime, authority grant, or autonomous host action. |
| Effectful local automation | Existing workflows, hooks, and command definitions that can cause host work | Existing local formats continue while their behavior is classified and migrated. They are not a new public extension ABI. | Provenance, normal host permission checks, and resource admission apply before effectful behavior runs. Until then, they remain explicitly trusted local automation. |
| Constrained public extension | Reusable panes, commands, data integrations, and later individually promoted surfaces | Side-effect-free manifest, static contribution catalog, serialized protocol, bounded fixed UI-state model, and host-managed lifecycle. | No raw renderer, ambient host objects, credentials, Client transport, or permission-plane access. Work runs through an isolated supervised boundary and brokered capabilities. |
| Trusted native integration | Existing internal or curated plugins that need raw renderer or host access | Explicitly experimental. It has a migration path but no implied stable compatibility promise. | An exact artifact receives a separate local trust approval. It is not capability-confined and does not carry the public tier's responsiveness or containment guarantee. Revocation is restart-required. |

---

## First Adopter and Release Order

The first adopter job is deliberately narrow: a power user opens a session-scoped companion view to inspect asynchronously refreshed workspace or session context and invokes one contextual command without leaving the session. The view is read-only from the host's perspective; it does not edit the prompt, transcript, permission policy, or global layout.

| Release | Includes | Must prove before the next release |
|---|---|---|
| Foundation | Core byte-aware live-path limits, manifest parsing without runtime import, baseline workloads, and resource/diagnostic instrumentation. No public executable SDK. | Core slow-consumer behavior is bounded and observable; the pilot has a defined latency, queue, and retained-memory budget. |
| Pilot | A host-owned session-companion reference contribution, one contextual command, one typed snapshot/read path, persisted non-secret options, and the supervised runtime/protocol. | The contribution meets the pinned workload and recovery gates without raw host access. |
| Public beta | The same narrow surface, a marketplace-free package lifecycle, and an independently authored beta extension that uses only public APIs. | An author who did not implement the host can create, package, install, inspect, enable, update, pin, roll back, disable, and diagnose it. |
| Surface promotion | Routes, additional pane types, settings integration, new theme roles, tools, workflows, agent contributions, and provider integrations. | Each surface has its own reference proof, interaction contract, security review, and benchmark case. |

Marketplace search, ranking, reviews, and hosted-distribution policy remain deferred. A minimal inspectable install, pin, update, and rollback path is part of the public-beta adoption bridge, not a marketplace.

---

## Actors

- A1. **Power user:** enables, configures, opens, updates, disables, and recovers installed contributions.
- A2. **Extension author:** publishes a data-only contribution, effectful local automation, or constrained public extension without depending on private host internals.
- A3. **Host:** owns rendering, input, focus, navigation, permissions, capability brokering, resource admission, lifecycle, and diagnostics.
- A4. **Administrator or local user:** explicitly enables an artifact closure, grants its requested authority, and can revoke it.
- A5. **Maintainer:** evolves the platform and promotes a surface only when its public evidence is sufficient.

---

## Key Flows

### F1. Inspect and enable a constrained public extension

- **Trigger:** A1 installs or updates an extension, or a project exposes a local extension source.
- **Steps:** The host performs bounded, non-executing, path-safe package intake; verifies a content-addressed closure; reads its side-effect-free manifest and static catalog without importing runtime code; shows the closure digest, requested capabilities, contributions, and conflicts; then waits for A4's explicit enablement even when the extension requests no capability. A4 grants requested authority separately.
- **Outcome:** An unenabled, incompatible, changed, or incompletely verified constrained-public artifact cannot execute. A project-local source is discoverable but not auto-trusted or auto-activated. An exact previously approved closure may be reused for a rollback in the same approval scope.
- **Covered by:** R2, R3, R4, R5, R6

### F2. Open the first managed surface

- **Trigger:** A1 selects the session companion from Plugins or the contextual command surface while a session is active.
- **Steps:** The host opens the one managed session pane, gives it focus, starts a generation-scoped request through the supervised runtime, and renders a host-owned fixed state model. It immediately clears previous-session content and labels loading work with the newly selected session.
- **Outcome:** The companion follows the selected session; changing session aborts the prior request and binds a new one. Closing, disabling, revoking, or crashing the pane returns focus to a defined host control. A resize follows the defined side-pane, fullscreen, or unavailable transition without a second competing request.
- **Covered by:** R8, R9, R10, R11, R12, R13

### F3. Refresh data after an event or reconnect

- **Trigger:** A visible contribution receives a volatile invalidation, reconnects, becomes visible, or its prior response overflows a queue.
- **Steps:** The host coalesces invalidations and fetches a host-bound, location- and session-scoped versioned snapshot through the closed broker protocol. It discards results from an older activation generation or snapshot version.
- **Outcome:** Extensions never treat volatile events as ordered or exactly-once state. A gap produces a marked refresh, not a silently stale view.
- **Covered by:** R9, R13, R14, R16, R17

### F4. Bound a slow path or unhealthy constrained public extension

- **Trigger:** A core live path or constrained-public queue, request, worker, terminal stream, attachment ingress, cache, or state model exceeds its host-set limit; a constrained public extension fails; or A4 revokes its approval.
- **Steps:** The host applies that channel's defined backpressure, coalescing, rejection, eviction, or resynchronization rule; aborts the affected public generation; reclaims its host-owned resources; and records the event.
- **Outcome:** Core interaction remains available for the bounded core and public tiers. A1 sees the affected contribution, reason, timestamp, and safe recovery actions without repeated alerts. A trusted native integration receives best-effort cleanup and a persistent restart-required status instead of a false containment promise.
- **Covered by:** R6, R7, R14, R15, R16, R17, R18, R19

### F5. Migrate a trusted native integration

- **Trigger:** A5 evaluates an existing native plugin or raw TUI integration.
- **Steps:** The maintainer inventories its privileges and contributions, maps any supported portion to a constrained public surface, and leaves the remainder explicitly trusted experimental until it has separate proof.
- **Outcome:** Existing integrations continue on an acknowledged trust tier; none becomes public merely because it already works in-process.
- **Covered by:** R1, R19, R21, R22

---

## Requirements

### Contract, identity, and trust

- R1. Supercode must keep data-only declarative contributions, effectful local automation, constrained public extensions, and trusted native integrations as separate tiers. Data-only formats retain their existing lightweight schemas and do not acquire executable-plugin lifecycle or capability requirements merely because they appear in the effective-extension inventory. Workflows, hooks, command definitions, and configuration that can cause host work are effectful automation, not inert declarative content. New or promoted effectful-automation surfaces must carry provenance, normal host permission checks, and resource admission before execution; existing local automation remains explicitly trusted local until migrated.
- R2. A constrained public extension must provide a side-effect-free manifest before any executable code loads. Its static catalog must include the extension identity, compatible API range, entry point, display name and purpose, contribution IDs and types, contribution scope, availability predicate, host entry mechanism, activation trigger, default keybinding candidates, requested capabilities, option schema, and resource request. The host resolves this catalog without activation and starts extension work only for a matching declared trigger.
- R3. The host must bind a manifest to a canonical source, artifact version, entry point, and content-addressed closure containing the manifest, entry point, locked executable dependencies, and native or WASM assets. Intake must be bounded, non-executing, and path-safe: it must limit archive/source expansion and reject path escapes, lifecycle/install code, and dynamic imports outside the verified closure. The host must verify the same closure at inspect, enablement, launch, update, and rollback; define manifest and wire-protocol versions plus deterministic compatibility and downgrade/failure rules; and define pin/update/rollback behavior before exposing a stable executable ABI.
- R4. The host must reject duplicate canonical extension IDs and duplicate contribution IDs within an extension. It must namespace public contribution IDs, make route/slot/keybinding ownership visible, use deterministic additive ordering, and persist user overrides separately from default declarations. Public slot replacement, subtree suppression, and enable-order takeover are not part of the first stable contract.
- R5. Every constrained public executable requires explicit enablement, even when it requests zero capabilities; a manifest may request authority but never grant it. Enablement, capability grants, and trusted-native approval are default-deny, bound to the exact verified closure and an approval scope—global installation or a canonical project/location, not a contribution's UI scope—and re-reviewed when the closure, requested authority, or approval scope changes. An exact prior approval may be reused only for a rollback to the same closure, grants, and approval scope. Public revocation stops new host calls, aborts active public work, and removes live contributions. Trusted-native revocation records a persistent deny state and requires restart of every host process that loaded the integration before it is effective; until then, the host must show restart-required rather than claim immediate containment.
- R6. The host must broker public-extension access to workspace data, network, credentials, processes, files, and external services. Public extensions receive only capability-authorized, minimized data; raw credentials and ambient environment are not exposed. The host alone owns Client transport, server discovery, and credentials; public runtimes receive only a closed broker protocol with host-issued opaque activation, location, and session handles and fixed response fields, never generic RPC selection or caller-selected identifiers. Public tools, workflows, providers, and agent contributions may not approve, alter, or bypass the host permission plane or inject privileged system instructions. Plugin-originated side effects retain plugin provenance and pass normal host permission checks.
- R7. For constrained public runtimes, the host must retain a public-runtime-inaccessible audit record of artifact closure, source, trust tier, enablement and grants with approver, activation/update/revocation/quarantine events, resource-limit events, and sensitive-operation decisions. It must exclude secrets and ordinary user payloads. On uninstallation, extension-owned options and caches are deleted while the host retains this stripped audit history for a documented bounded period; current contribution status is removed. Trusted-native and effectful-local audit entries are best-effort host diagnostics, not integrity or containment evidence.

### Runtime and protocol boundary

- R8. A constrained public executable must run behind an isolated, killable supervised boundary and communicate through bounded serialized messages. A worker or process boundary alone is not sufficient: the host must enforce its granted authority and hard CPU/memory limits across the extension and its descendants, including inherited authority, child processes, storage, descriptors, network egress, request rate, and external-call concurrency. If a supported target cannot enforce these controls, constrained public executables are unavailable there. Direct JSX, renderer, store, reactive host-object, global-input, or synchronous render/input-hook access remains trusted experimental only.
- R9. Public TUI extension traffic must use a serializable, closed Schema/Protocol broker contract. The host alone holds the generated Client; the public runtime receives neither Client nor a generic RPC surface. TUI runtime code must not depend on Core or Server directly; public Server or Protocol changes require the generated Client workflow described by the repository standards.
- R10. The initial stable UI contract is one host-rendered, session-scoped companion pane with a fixed state/action schema, not arbitrary pages, slots, layouts, trees, or terminal markup. That schema defines maximum UTF-8 text, model bytes, rows, actions, nesting, and update rate; the host virtualizes bounded rows, coalesces the latest valid state per visible generation, and rejects or degrades an invalid model. The host owns placement, one selected pane, focus, navigation, visibility, and teardown. Its published contract declares minimum side-pane and fullscreen dimensions: above the side-pane minimum it shows the pane; below that threshold it switches atomically to fullscreen while preserving the active generation and current focus state; below the fullscreen minimum it unmounts, aborts the request, records an unavailable reason, and returns focus to the composer or most recent valid host control. When a mounted pane returns to a wider terminal, the host restores its selected presentation without stealing focus or starting a competing request. A pane unmounted for insufficient viewport becomes available again but does not auto-open or steal focus; reopening starts a new generation. Opening the pane focuses it; closing, disablement, revocation, or failure returns focus to the same fallback. A session switch immediately clears prior-session content, shows a host-labeled loading state for the new session, and binds a new request; without an active or applicable session, the host unmounts the pane and presents an unavailable reason. Hidden initial-beta panes are unmounted rather than retained indefinitely.
- R11. Every user-invokable contribution must be discoverable from installed-extension details and its declared host entry point. The host must show applicability or an unavailable reason. Effective binding precedence is active modal or text entry, reserved host bindings, an explicit user binding in its exact context, host contextual bindings, then extension defaults; a default extension binding never wins a collision. If a user binding conflicts with another non-reserved effective binding in the same context, the binding editor must require explicit reassignment: confirmation removes the prior effective binding in that context, and cancellation leaves the requested command unbound. Command and help UI must always show one unambiguous effective binding.
- R12. The host must render public UI from semantic theme roles and preserve its focus, selected, disabled, pending, feedback, and degraded-state semantics. Extension status must not rely on color alone; all recovery actions must be keyboard reachable; supported reduced-color terminals must retain distinguishable text or symbols. Async refresh, failure, and recovery updates must never steal focus; they must remain available through a persistent textual, keyboard-navigable status path. A new role requires a host theme-contract change rather than a plugin-specific raw color.

### Data, state, and lifecycle

- R13. Public data providers must use pull-style, host-bound, location- and session-scoped versioned snapshot/read operations; the public runtime cannot substitute arbitrary identifiers. Volatile events are coalescible invalidations only, never authoritative ordered delivery. Activation, reconnect, visibility, overflow, and stale-data refresh all fetch a current snapshot; incomplete or last-good data is visibly marked and offers the applicable retry, reconnect, configure, or dismiss action. The host must apply this state/action contract:

  | State | Content and transition | Available action |
  |---|---|---|
  | Loading for current session | Clears old-generation or old-session content and labels the current host session. Closing or an inapplicable session aborts and unmounts it; a session switch aborts the old generation and immediately enters a new loading state when applicable. | Return to host work; opening again starts a new generation when applicable. |
  | Ready or empty | Shows only the current session's verified snapshot. | Refresh through a new bounded request. |
  | Stale, partial, or refreshing | Retains only same-session last-good content, labels its incompleteness, and starts a bounded refresh without moving focus. | Retry or reconnect. |
  | Blocked | Shows the host-owned missing configuration, capability, or permission reason; it does not retry in the background. | Configure, request approval, or return to host work. |
  | Retryable failure | Shows the failure and bounded retry count without moving focus. After the host-defined retry limit, transitions to quarantine. | Retry while permitted, or return to host work. |
  | Quarantined | Stops automatic activation and retains no live worker or pending request. | Inspect diagnostics, explicitly reload when allowed, disable, or return to host work. |
  | Cancelled or unavailable | Shows no prior content as current; the companion is unmounted when the session or viewport is unusable. | Return to host work or reopen after the condition changes. |

- R14. The host must give every constrained-public activation an immutable generation lease and abort signal. A disabled, replaced, revoked, or timed-out generation cannot register a contribution, apply a result, or reuse a stale message after its lease expires. The host defines bounded drain, kill, restart, and quarantine behavior for public workers and their descendants. Trusted-native cleanup is best effort only and its effective revocation remains restart-required under R5.
- R15. The platform must distinguish durable non-secret options from live runtime state. Reload and re-enable may restore compatible durable options; constrained-public disablement, revocation, and uninstallation destroy live registrations, listeners, timers, workers, queues, caches, and secret material. Uninstallation deletes extension-owned persisted data unless the user explicitly exports it, removes current status, and retains only R7's stripped host audit history. Any versioned state handoff is host-mediated and cannot preserve a live generation. Trusted-native disablement requests its normal cleanup but is labeled restart-required until the loaded host processes restart.

### Performance, memory, and recovery

- R16. Before a public executable surface ships, Supercode must independently bound and instrument the core slow-consumer paths: SSE/streamed-event outboxes, persistent-terminal outboxes and TUI pending buffers, aggregate attachment ingress, retained cached projections, and companion-state admission/rendering. The benchmark suite must cover cold launch, activation, p50/p95 keypress-to-paint, streamed-update-to-paint while scrolling, companion state application, pane/session/navigation changes, command interaction, reload, queue high-water marks, process RSS/heap, and recovery. Workloads, hardware, terminal, repository, and enabled-extension set must be pinned.
- R17. Resource requests in a manifest are requests, not limits. The host sets an aggregate process envelope and per-extension or per-tier admission budget, tags host-owned queues, caches, listeners, timers, registrations, jobs, and worker activity by owner, and reports their counts, bytes, duration, and high-water marks. Hard per-extension CPU and memory limits require R8's isolated, platform-enforced runtime and a kill/quarantine action on overage. Shared-process RSS/heap remains process telemetry; aggregate admission limits, owner-tagged host allocations, and enabled-versus-disabled regression tests provide attribution and acceptance evidence only, never a false per-plugin memory-enforcement claim.
- R18. Every live channel must have a documented byte limit, producer action, loss rule, recovery mechanism, visible user signal, and overflow test. The first policy matrix is:

  | Channel | Limit and producer action | Recovery rule |
  |---|---|---|
  | SSE and streamed-event feeds | Bounded cumulative encoded bytes; disconnect or resynchronize a slow consumer rather than retain unbounded events. | Reconnect and read current state; volatile events are never treated as authoritative. |
  | UI invalidations and extension refresh notices | Bounded bytes; coalesce to the newest invalidation and discard obsolete notices. | Read a versioned snapshot after reconnect or overflow. |
  | Snapshot/RPC responses and worker messages | Bounded request and response bytes; cancel superseded work and reject oversize payloads. | Retry a new generation-scoped request; stale results are discarded. |
  | Companion state model | Bounded fixed-schema bytes, text, rows, actions, nesting, and update rate; coalesce to the latest visible-generation state and reject or degrade invalid models. | Keep the last valid same-session state only when it can be labeled stale or partial; otherwise show the defined state/action result. |
  | Terminal output | Bounded rolling output; apply producer backpressure where available, otherwise discard old rendered bytes with a visible gap marker. | Retain a bounded scrollback window and offer host-supported reconnection or re-open behavior where available. |
  | Durable user actions | Admission-bound and idempotent; reject or apply backpressure rather than silently drop. | Report the admission result and allow an idempotent retry. |
  | Attachments | Enforce individual and aggregate raw/wire limits before decode or expansion. | Reject with a clear size/budget reason; no lossy resynchronization. |
  | Caches and hidden projections | Byte-budgeted and evictable. | Rehydrate from durable state or a fresh snapshot. |
- R19. The host must expose persistent constrained-public extension and contribution status with identity, verified closure, source, affected surface, timestamp, failure class, limit cause, and safe actions: retry or reconnect, reload when allowed, disable, copy diagnostics, and return to host work. Automatic retry and quarantine limits must prevent alert loops. A failure state must preserve safe last-good content only when it remains accurate enough to label as stale or partial. Trusted-native status must instead state its best-effort cleanup and restart-required boundary.

### Proof, promotion, and migration

- R20. The reference contribution must prove only the first vertical slice: a managed session companion, contextual command/keybinding, asynchronous versioned data read through the closed broker, persisted non-secret option, semantic styling, diagnostics, generation-aware teardown, fixed-state-model admission, and bounded recovery. It must compile against the restricted public SDK and have no raw host access.
- R21. A surface becomes stable only after Foundation establishes the policies and budgets, Pilot validates them, a reference implementation proves that surface, and an independently authored beta extension completes the documented bounded package intake, create, package, install, inspect, explicit enablement, update, pin, roll back, disable, and diagnose flow using public APIs only. Each later surface needs its own evidence matrix; a pane proof does not stabilize effectful local automation, tools, workflows, agents, routes, or new theme roles.
- R22. Existing trusted native integrations and effectful local automation must be inventoried and classified. The host must offer migration guidance for each supported data-only or constrained-public subset, retain explicit native approval or local-automation provenance for the remainder, and never infer a stable public guarantee from legacy behavior.

---

## Acceptance Examples

- AE1. **Covers R1–R5.** Given a project-local constrained-public package whose API range, content closure, archive path, capability grant, or contribution ID is invalid, when Supercode discovers it, then bounded intake reports the reason and catalog without importing runtime code, running lifecycle code, or activating it.
- AE2. **Covers R5, R6, R8, R9, R14.** Given an enabled public extension is updated or A4 revokes it, when the host detects the changed closure or revocation, then prior authority does not transfer, active broker calls stop, the worker is killed or quarantined under its enforced limit, and the old generation cannot send a result into the new or disabled generation.
- AE3. **Covers R10–R12.** Given a user opens the session companion from the contextual command surface, then the host focuses the managed pane, preserves composer typing while the composer is focused, applies the defined side-pane/fullscreen/unavailable resize transition without stealing focus, returns focus when no supported viewport remains, clears old-session content before labeling the new session's load, and uses semantic host roles in light, dark, and reduced-color terminals.
- AE4. **Covers R13, R14, R18, R19.** Given a visible data pane disconnects, its invalidation queue overflows, or its retries are exhausted, then it labels only same-session last-good data stale or partial, coalesces obsolete events, requests a current snapshot, rejects an old-generation result, and transitions to the defined retry, quarantine, or recovery action.
- AE5. **Covers R16–R18.** Given a slow SSE consumer, persistent terminal consumer, oversized attachment, invalid companion state model, or extension message producer, then the channel follows its documented byte, rate, and recovery rule; core interaction remains within the pinned workload budget; and diagnostics attribute host-owned retained work to its owner or subsystem.
- AE6. **Covers R7, R15, R19, R20.** Given the reference contribution is enabled, used, reloaded, disabled, and uninstalled, then compatible non-secret options follow the documented retention rule; all live resources disappear after teardown; current status disappears on uninstall; and only the bounded stripped host audit history remains.
- AE7. **Covers R5, R20–R22.** Given an author who did not implement the host publishes the beta extension, then they can complete the supported verified package lifecycle with public documentation and diagnostics; a legacy native integration remains visibly trusted experimental and restart-required after revocation until its constrained subset independently passes the same evidence gate.

---

## Success Criteria

- Foundation establishes measured budgets and a channel-specific overflow policy; Pilot validates them before a public executable ABI is committed.
- A power user can use the first session companion without private TUI internals, silent keybinding conflicts, stranded focus, stale unmarked data, or raw host access.
- A public extension cannot obtain enablement, authority, credentials, Client transport, direct host objects, or permission approval through its manifest, project location, update, or contribution type.
- Maintainers can distinguish process-wide RSS/heap from owner-tagged host resources and can identify the workload, artifact, and recovery path behind a regression.
- An independent author completes the public-beta lifecycle using only the constrained contract; each later surface earns stability separately.

---

## Scope Boundaries

### Deferred

- Marketplace browsing, ranking, reviews, hosted registry policy, and rich discovery UX.
- Broad public routes, arbitrary slots, new theme-role registration, tools, workflows, agent contributions, provider transports, and integrations beyond individually promoted surfaces.
- A generalized untrusted marketplace before the supervision, broker, package, and operational model have been proven.
- Promotion of raw renderer/store access, global input interception, arbitrary tree mutation, slot replacement, subtree suppression, or session-request mutation to a stable public API.

### Outside Supercode's product identity

- An unrestricted in-process scripting environment that can mutate arbitrary TUI state, intercept global input, inherit ambient credentials, or consume unlimited host resources.
- Treating a successful manifest parse, enabled plugin, sidecar process, or passing unit test as proof of responsive, memory-safe, or capability-confined behavior.

---

## Key Decisions

- **Containment before public executable code:** a stable public extension needs a host-rendered serialized contract and supervised runtime. Trusted native code remains possible but honest about its limits.
- **Core responsiveness ships first:** byte-aware limits and recovery for existing SSE, terminal, attachment, and cache paths are a separately valuable Foundation release, not work deferred behind a plugin SDK.
- **One vertical slice before broad surface area:** the session companion establishes the adoption, focus, data, lifecycle, and recovery model without stabilizing unrelated UI or agent APIs.
- **Artifact-bound enablement and approval:** a manifest describes what an extension asks for; only a local user or administrator enables a verified content closure and grants authority to it.
- **Fixed host-rendered state, not a serialized app:** the first public pane can provide bounded companion state and actions, while the host keeps layout, row virtualization, paint scheduling, focus, and terminal markup.
- **Events invalidate; snapshots inform:** stable extensions refresh from versioned reads instead of treating volatile transport delivery as authoritative state.
- **Evidence promotes surfaces:** reference and independently authored beta extensions establish a surface's contract, but no proof transfers automatically to a different surface.

---

## Dependencies and Assumptions

- Existing semantic TUI contributions, theme tokens, workflow/skill/command surfaces, Client/Schema/Protocol boundaries, and benchmark tooling are useful foundations. Their current internal shapes, especially direct renderer access, Client injection, slot replacement, workflow execution, and hooks, are not automatically public contracts.
- The package dependency direction remains Schema → Core and Protocol, then Core and Protocol → Server; TUI runtime code talks to Server through Client.
- Specific latency, byte, CPU, storage, and memory limits will come from pinned representative measurements, not from the existing single-machine baseline alone.
- The exact supervised runtime technology may be a subprocess, worker, WASM store, or another boundary, but it must satisfy R8's isolated platform-enforced limits before public executable release.
- Research grounding, including confidence limits, is preserved in `supercode-extensibility-performance-research/report.md`.

---

## Questions for Planning

- Which runtime boundary can enforce R8's hard limits on supported platforms with acceptable cold-start and RSS overhead, and how will its closed broker be tested for inherited-authority and identifier-substitution escape paths?
- What initial quantitative budgets should the Foundation use for each pinned workload and channel, including the aggregate process envelope and per-tier admission behavior?
- Which package artifact formats and local sources are supported in the public beta, and how will bounded content-closure verification, pinning, update review, rollback, and approval scopes appear in the existing configuration experience?
- What schema and state-migration rules permit compatible durable option handoff without preserving an old generation's live state?
- After the session companion, which single next surface has a demonstrated user need sufficient to justify its own promotion proof?
