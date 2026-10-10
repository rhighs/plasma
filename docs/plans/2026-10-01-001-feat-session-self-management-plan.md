---
title: Session Self-Management and Live Model Routing Plan
type: feat
status: active
date: 2026-10-01
deepened: 2026-10-01
---

# Session Self-Management and Live Model Routing Plan

## Summary

Extend the existing `tools.supercode` namespace with atomic controls to inspect a bounded redacted self snapshot, validate and change a model route, set a session-local theme intent, manage labeled operational prompts through the durable inbox, control descendant execution, and inspect or compact context. Reuse current Session events, inbox, execution claims, context machinery, and TUI theme context rather than introducing a second scheduler or administration framework.

Make remote OpenAI-compatible catalogs useful for Varco by adding an authoritative discovery mode and separate catalog, inference, and Fast-tier evidence. Display the same advisory provider/model health in native tools and the existing TUI model/provider lists. Reads stay pure; automatic checks originate from configured provider activation or route changes.

---

## Problem Frame

Supercode already exposes model search and limited session-tree tools, while its HTTP/TUI surfaces can inspect context, mutate the current model, and manage inbox items. Agents cannot use those capabilities coherently: they cannot inspect a safe effective snapshot, a model switch can persist an unresolvable reference, operational follow-up work is not exposed as a first-class native action, and raw config/provider objects are unsafe because they may contain substituted credentials.

Varco is a user-configured OpenAI-compatible provider. A static model list can drift from what the credential can currently access, while standard `GET /models` does not prove inference health or support for OpenAI Fast mode. The implementation must preserve those distinctions rather than turning one successful request into a broad health claim.

---

## Requirements

- R1. A remotely configured OpenAI-compatible provider can opt into authoritative discovery. Within one service lifetime, a successful `GET /models` refresh defines its current deployed model IDs; a later failed refresh retains that list as stale, and a successful empty list is valid. After restart, the inventory begins unknown and an initial failed refresh is unavailable.
- R2. Varco can use authoritative discovery without becoming a built-in provider or committing its URL, credentials, or local configuration. OpenAI-compatible Responses endpoints participate in the same discovery path as Chat-compatible endpoints.
- R3. OpenAI canonical metadata may enrich an exact discovered model ID, but Supercode must not infer Fast, context limits, or other capabilities from a name. Fast is a closed candidate mode and becomes verified only under an explicit provider probe policy when a bounded real request reports `fast` or its documented `priority` alias; downgrade to `default` is unsupported.
- R4. Catalog reachability, physical-route runtime health, and Fast verification are separate timestamped states. Health combines configured automatic host probes with observed physical model attempts, becomes unknown when stale, and never exposes credentials or user/session content.
- R5. Native tools provide a concretely bounded self snapshot covering safe installation identity, current session and descendant counts, current/default model, pending operational-prompt counts and first page, context estimate, safe effective settings with source/redaction metadata, catalog freshness, theme intent, and advisory health. Redaction/allowlisting happens before serialization or durable recording.
- R6. A session can select a cataloged model through an already configured provider after traffic-free route validation. Authoritative providers reject IDs absent from the live/last-good catalog. Non-authoritative providers may allow unlisted IDs only through explicit default-off policy plus configured capability/limit templates. Selecting Fast additionally requires current verified evidence. A failed validation, proof, or commit precondition leaves the prior selection unchanged; a successful change applies at the next logical step.
- R7. Model and theme choices are durable session-local overrides with reset and one-step rollback. An override-free child inherits the nearest ancestor override live, so propagation stops at override boundaries; reset selects inheritance. Theme state is tri-state: inherit, override with a name, or override with explicit unset. Forks are independent roots and snapshot the effective route and effective requested theme intent. Model rollback restores the exact prior effective route; theme rollback restores the exact prior requested intent state, never a client-rendered fallback.
- R8. An agent can list, add, steer, park, and cancel labeled pending operational prompts through existing synthetic inbox admission. Prompt ownership is explicit, admissions accept a bounded stable idempotency key, and pending plus rolling admission/wake/compaction limits provide backpressure without imposing a lifetime autonomy cap. No Task table, scheduler, or independent completion record is added.
- R9. An agent can inspect the existing context breakdown and request existing manual compaction. Context operations preserve the complete durable transcript and aggregate queued state from inbox plus running/completed/failed/interrupted state from existing compaction messages/errors.
- R10. Native reads and mutations carry an explicit agent principal scoped to the caller and its descendants, never ancestors, siblings, or unrelated sessions. User Client calls carry the authenticated local-user principal instead; native tools cannot obtain or impersonate it. Agent operations default to self and may target a descendant; foreign and nonexistent targets are indistinguishable. Execution can be interrupted or non-blockingly awakened through existing Session ownership behavior.
- R11. A bounded step-boundary status hook injects current route/health age, context pressure, pending operational-prompt counts, parked/running state, and a concise capability glossary. It never injects complete queues, raw settings, paths, or secrets.
- R12. The existing TUI model picker, provider settings, theme context, and pending-work surface display the same route, theme intent, freshness/health, and labeled operational prompts without modal approvals or mandatory agent narration. Status styling uses semantic feedback tokens.
- R13. Public Protocol changes follow Schema → Protocol → Server → generated Client → TUI dependencies, with generated clients rebuilt from `packages/client` and no direct Core/Server dependency from TUI.
- R14. All remote catalogs, durable identifiers, errors, credential origins, redirects, probe traffic, agent-originated queue admissions/wakes/compactions, low-disk writes, and native outputs have host-owned byte/count/rate/origin bounds. Explicit authenticated-user actions retain their existing controls. Safety backpressure does not impose a total number of autonomous continuations over the session lifetime.

---

## Scope Boundaries

- No global or project config editor, credential reader/writer, arbitrary endpoint creation, arbitrary provider headers/body mutation, permission editor, service administration, or database access tool.
- No general routing-rule language or host-selected cost/latency optimizer. This slice changes explicit model routes; subagent calls retain their existing explicit override.
- No second task scheduler, recurring/delayed jobs, independent operational-prompt completion records, or exactly-once claim for provider/tool side effects.
- No durable transcript editing or deletion. Context management only changes the model-visible view through existing compaction.
- No claim that `/models` proves inference health, feature support, billing capacity, or service-tier eligibility.
- No continuous probing of every model and no network traffic triggered by reads or rendering. Automatic inference probes and requested Fast verification require explicit provider policy, are limited to provider activation and selected-route changes, are rate-limited, and may consume provider quota.
- No unlisted-model fallback for authoritative providers. Non-authoritative fallback is default-off and requires an explicit safe model template; it is not inferred from `Model.Info.default()`.
- No built-in Varco endpoint, key, or provider declaration in repository source.
- No general cost-accounting or spend-control framework. Operational work retains existing agent-step/provider controls plus the explicit rolling wake/admission limits in U4; the agreed no-lifetime-cap behavior means total lifetime spend is not capped by this slice.

### Deferred to Follow-Up Work

- **Theme catalog/control channel:** this slice stores a session-local requested-theme state (`inherit | name | unset`) and lets each attached TUI resolve it against its own built-in/custom theme catalog, visibly falling back when unavailable or explicitly unset. Rollback and fork semantics cover the server-known requested intent, not a rendered fallback. Enumerating client-only custom themes or acknowledging application back to the server is deferred.
- **General session preference overlays:** theme is the only presentation key in this slice. Do not turn it into an arbitrary settings map.
- **Persistent health history and fleet-wide routing:** health remains advisory and location-scoped; this plan does not create monitoring storage or an autonomous load balancer.

---

## Context & Research

### Relevant Code and Patterns

- `packages/core/src/tool/plugin/supercode.ts` owns the current native namespace, bounded tree/transcript reads, and credential-safe model projection. Extend it rather than adding a second registry or ambient Code Mode API.
- `packages/core/src/session/session.ts`, `packages/core/src/session/inbox.ts`, and `packages/schema/src/session-inbox.ts` already provide durable/idempotent prompt admission, synthetic system work, queue/steer delivery, cancellation, and safe-boundary ordering.
- `packages/core/src/session/execution/restart.ts` and the process-local execution claim provide restart recovery. They do not guarantee exactly-once external side effects.
- `packages/protocol/src/groups/session.ts`, `packages/core/src/session/context-breakdown.ts`, and `packages/core/src/session/compaction.ts` already own context inspection and transcript-preserving compaction.
- `packages/core/src/plugin/provider/discovery.ts` polls OpenAI-compatible `/models`, resolves stored credentials host-side, and keeps the last successful result. `packages/core/src/provider/probe.ts` provides bounded decoding but its success means catalog reachability only.
- `packages/core/src/session/session.ts` currently persists any `Model.Ref`, while `packages/core/src/session/runner/model.ts` later requires the reference to exist in the catalog. Route construction must move before the durable switch.
- `packages/schema/src/session-event.ts`, `packages/core/src/session/projector.ts`, and `packages/core/src/task/runner.ts` already persist model selection. Current TaskRunner copies the parent route; this plan changes non-overridden children to resolve it live while forks remain independent snapshots.
- `packages/tui/src/component/dialog-model.tsx`, `packages/tui/src/component/settings/server-model-list.tsx`, `packages/tui/src/component/settings/providers/tab.tsx`, and `packages/tui/src/routes/session/index.tsx` are the existing user-visible model, provider, and pending-work surfaces.
- `packages/protocol/src/groups/provider.ts`, `packages/server/src/handlers/provider.ts`, and `packages/client/script/build.ts` define the public provider route and generated-client path.

### Institutional Learnings

- `docs/solutions/` is absent. Current repository guidance requires Location-scoped provider/model/tool services, minimal durable Session facts, and Client-only TUI access.
- Provider and model reads deliberately wait for plugin activation rather than returning a partial cold-start catalog. Preserve the retryable `503` behavior.
- Context breakdown is an estimate that mirrors request selection without running side-effectful hooks. Native output must label it as estimated rather than recomputing tokens.
- Config entries have already expanded `{env:...}` and `{file:...}` values before generic API reads. CLI debug redaction is not a safe server boundary; native self output needs structural allowlisting in Core.

### External References

- OpenAI model listing: <https://developers.openai.com/api/reference/resources/models/methods/list>
- OpenAI Fast mode: <https://developers.openai.com/api/docs/guides/fast-mode>
- OpenAI rate limits: <https://developers.openai.com/api/docs/guides/rate-limits>
- OpenAI error handling: <https://developers.openai.com/api/docs/guides/error-codes>

---

## Key Technical Decisions

| Decision | Resolution | Rationale |
|---|---|---|
| Discovery authority | Extend `discover` with an explicit authoritative mode; keep the current boolean/loopback behavior compatible | Varco needs live IDs to remove retired models, while other configured providers may intentionally retain declared models |
| Unlisted IDs | Reject them for authoritative providers; for non-authoritative providers require explicit policy plus configured capabilities/limits | Avoid bypassing a live inventory or inventing tool/context support from a short probe |
| Fast | Treat only `fast` as a closed candidate and commit it only after policy-enabled normalized returned-tier evidence | `/models` does not advertise Fast support, and accepted requests may downgrade to default |
| Health evidence | Keep catalog freshness separate from runtime health; use traffic-free configuration generations for validation and post-hook physical generations for attempt evidence | One state cannot honestly represent listing, model execution, tier handling, or a route after credentials/config change |
| Probe content | Use a fixed non-user prompt, minimal output, `store:false` when supported, the configured protocol, and no session transcript | A real request is required for inference/tier evidence, but no user content should leave the session for health checking |
| Health persistence and coordination | Observations are Location-scoped and ephemeral; a process-global coordinator enforces traffic/backoff by non-secret physical-route fingerprint | Restart must not preserve false health, while many Locations may share one endpoint/account |
| Model mutation | Perform traffic-free route validation, optional Fast proof, and a revision/generation-guarded commit; use a distinct inference probe only for health or Fast proof | Prevent an invalid durable switch and close validation-to-commit races without making ordinary selection depend on transient capacity |
| Inheritance and rollback | Override-free descendants resolve the nearest ancestor override live; propagation stops at an override boundary; reset removes the override; mutation facts carry exact prior snapshots; forks snapshot | Preserves branch-local behavior and deterministic replay while keeping rollback distinct from reset |
| Theme intent | Persist a tagged local state (`inherit`, `name`, `unset`); descendants inherit the nearest override, while attached TUIs resolve/fallback locally | Distinguishes reset from rollback-to-explicit-unset without pretending the server knows a rendered fallback or adding a generic settings framework |
| Operational prompts | Reuse synthetic inbox `description` plus reserved tool-owned metadata; require a stable logical idempotency key | Provides visible/idempotent pending prompts without another task system or dishonest completion state |
| Command authorization | Shared Core commands require either authenticated local-user or caller-rooted agent principals; reserved operational-prompt ownership applies to queue mutation | Keeps user controls usable while preventing native tools from escalating to user-wide Session authority |
| Safe settings | Return a closed entry shape with path, safe value or typed redaction reason, source scope, and mutability; never serialize raw `Config.Entry`, `Provider.Info`, headers/bodies, URL userinfo/query, or credentials | Redaction after serialization is too late because tool output is durable model-visible content |

### Health State Contract

Catalog and runtime state remain separate:

| Surface | States | Evidence |
|---|---|---|
| Provider catalog | `unknown`, `reachable`, `stale`, `unavailable` | Automatic authenticated `/models` refresh; stale exists only after a success in the current service lifetime |
| Model runtime | `unknown`, `checking`, `healthy`, `degraded`, `unavailable` | Configured selected-route probe or observed physical model attempt, keyed by physical-attempt generation and linked configuration generation |
| Fast | `unknown`, `checking`, `verified`, `unsupported`, `degraded` | Requested `fast` plus normalized returned `fast`/`priority` evidence for that bounded call |

Classification rules:

- Completed inference is healthy. Only typed, unambiguous authentication, permission, no-route, and model-not-found failures are unavailable; Core never classifies by parsing error text.
- Typed temporary rate limit/provider-internal/timeout/transport failures are degraded and honor bounded `Retry-After` plus jittered backoff.
- Typed billing/spend/quota failures make runtime health unavailable and are not retried automatically; they do not by themselves prove anything about Fast support.
- User interruption, content filtering, and user-prompt validation failures do not change health.
- Evidence includes source and observation time. Expired evidence becomes unknown rather than remaining green indefinitely.
- Reads are pure. Automatic inference checks and requested Fast verification require provider opt-in and originate only from activation or route changes. A process-global coordinator applies provider/location token buckets, negative caching, bounded `Retry-After`, attempt ceilings, and one concurrent check per physical route. A policy-disabled Fast request fails closed without a probe or commit; no menu render scans models.

Fast mutation outcomes are closed:

| Request/result | Fast state | Does `model_set` commit `#fast`? |
|---|---|---|
| Local route validation fails | `unknown` | No; preserve prior selection |
| Response reports `fast` or `priority` | `verified` | Yes |
| Response reports `default` or another tier | `unsupported` | No |
| Typed transient/provider failure | `degraded` | No |
| Response succeeds without returned tier evidence | `unknown` | No |
| Provider probe policy is disabled | unchanged, or `unknown` when none exists | No; return `probe-policy-disabled` |
| Probe budget is exhausted | unchanged, or `unknown` when none exists | No; return bounded retry time |
| Typed auth/quota/model failure | unchanged; runtime health updates by typed code | No |
| User interruption, content filtering, or input rejection | unchanged | No |
| Evidence expires | `unknown` | Existing selection remains explicit; the next new Fast selection requires verification |

---

## Open Questions

### Resolved During Planning

- **What is mutable?** The current model route and requested theme name only. All other settings are inspectable through a typed safe view, not generically editable.
- **How do children inherit?** A child with no local override resolves the nearest ancestor override live. Propagation stops at an override boundary, so a grandchild below an overridden child follows that child rather than the root. Reset selects inherit. A fork is an independent root and snapshots the effective route and requested theme intent, including explicit unset.
- **Can unlisted IDs run?** Not on an authoritative provider. A non-authoritative provider may opt in only with configured capability and limit templates; otherwise route validation rejects the ID.
- **What proves Fast support?** A bounded real request whose normalized response reports `fast` or the documented `priority` alias. Catalog metadata only creates a candidate.
- **What is reset versus rollback?** Reset removes a model override or selects theme `inherit`. Model rollback restores the exact prior effective route recorded by the last mutation, even if its source has since changed. Theme rollback restores the prior tagged requested intent (`inherit | name | unset`), not a TUI fallback. Model operations validate before commit.
- **What happens after terminal failure?** Pending operational prompts remain visible. Only `queue` items derive `parked`; `steer` items remain pending on the stopped Session. Process restart may recover a still-claimed execution; terminal provider failure or user interruption requires explicit descendant/self resume or reroute.
- **Are health observations durable?** No. They are advisory Location state and restart as unknown.

### Deferred to Implementation

- **No product behavior is deferred.** Exact internal helper names and the opaque route-fingerprint representation may follow existing code patterns, but the origin, byte, count, rate, freshness, and output contracts above are fixed for the first implementation.

---

## CE Review Resolution

| Review | Material resolution |
|---|---|
| Architecture and feasibility | Moved attribution to per-transport post-hook attempt tokens, separated configuration/physical generations, added read leases plus topology/placement commit guards, cross-Location create/move validation, global inheritance invalidation, replay/transfer/fork versioning, migration/generated surfaces, and the TUI `local.tsx` boundary |
| Security | Added authoritative/unlisted separation, field-level config provenance, credential-origin trust binding, no-follow catalog/probe requests, closed errors, catalog/probe budgets, explicit command principals, internal-only operational ownership, bounded identifiers/outputs, atomic wake gating, rolling agent-work limits, and low-disk backpressure |
| Agent-native parity | Added tri-state session theme intent, caller-subtree reads/mutations, override-boundary inheritance, reset versus rollback, queryable compaction/execution state, dynamic status injection, non-blocking guarded wake, explicit settings provenance/redaction, and visible TUI controls |
| Scope guardian | Reused existing synthetic inbox fields/APIs, defined park, made `self_get` concretely bounded, narrowed tier work to Fast, and kept reads pure |
| Coherence and adversarial | Centralized policy-enabled Fast verification in every Session mutation/move path, added typed Bus aborts and route-generation leases, closed the Fast transition table, corrected restart/stale/park semantics, defined transfer as an independent snapshot root, bounded operational listing, normalized Chat/Responses tier evidence, and added composer conflict handling |

The scope review proposed removing reset, automatic inference probes, and authoritative discovery. Those recommendations are not adopted because reset/rollback, automatic health checks, and provider-verified Varco inventory are explicit agreed outcomes. Their complexity is instead bounded: reset uses nearest-override inheritance rather than a captured baseline, probes are provider-opt-in and never read-triggered, and authoritative mode rejects absent/unlisted IDs. Snapshot child inheritance is also rejected because the user selected inheritance with child override rather than copy-at-creation; forks remain snapshots because they are independent roots. The security review proposed a provider-spend budget; this plan adopts rolling admissions, wake, and compaction budgets, but not a lifetime or currency cap because provider prices are unavailable and the agreed requirement permits indefinite operation over time.

---

## High-Level Technical Design

> *This illustrates the intended approach and is directional guidance for review, not implementation specification. The implementing agent should treat it as context, not code to reproduce.*

```mermaid
flowchart TB
  Config[Configured provider and host-owned credentials] --> Discovery[Existing discovery poll]
  Discovery --> Catalog[Location model catalog plus freshness]
  Catalog --> Route[Traffic-free route validation]
  Route --> Selection[Ordinary durable route and rollback state]
  Route --> Probe[Policy-enabled route or Fast probe]
  Probe --> Selection
  Runtime[Observed physical LLM attempts] --> Health[Advisory health service]
  Discovery --> Health
  Probe --> Health
  Health --> Native[tools.supercode models and self snapshot]
  Health --> API[Protocol and generated Client]
  API --> TUI[Model, provider, and queue surfaces]
  Native --> Inbox[Existing synthetic Session inbox]
  Native --> Context[Existing context breakdown and compaction]
  Native --> Execution[Existing interrupt and wake controls]
  Selection --> Theme[Session-local theme intent]
  Theme --> TUI
```

The host always resolves endpoint, protocol, and credential data. Neither the model nor TUI sends a URL, key, header, or provider request body to a health or routing operation.

---

## Implementation Units

```mermaid
flowchart TB
  U1[U1 Live catalog and route validation]
  U2[U2 Advisory health evidence]
  U3[U3 Durable session controls]
  U4[U4 Native self tools]
  U5[U5 Client and TUI parity]
  U1 --> U2
  U1 --> U3
  U2 --> U3
  U2 --> U4
  U3 --> U4
  U2 --> U5
  U3 --> U5
  U4 --> U5
```

### U1. Add bounded authoritative discovery and safe route validation

**Goal:** Make a configured remote OpenAI-compatible provider's live inventory authoritative when requested, project only defensible OpenAI metadata/Fast candidates, and validate routes through configured policy without first persisting an invalid session selection.

**Requirements:** R1, R2, R3, R6, R14.

**Dependencies:** None.

**Files:**
- Modify: `packages/schema/src/config.ts`
- Modify: `packages/schema/src/config/provider.ts`
- Modify: `packages/core/src/config.ts`
- Modify: `packages/core/src/config/plugin/provider.ts`
- Modify: `packages/core/src/config/discovery.ts`
- Modify: `packages/core/src/integration.ts`
- Modify: `packages/core/src/plugin/provider/discovery.ts`
- Modify: `packages/core/src/provider/probe.ts`
- Modify: `packages/core/src/model.ts`
- Modify: `packages/core/src/model-resolver.ts`
- Modify: `packages/core/src/variant.ts`
- Test: `packages/core/test/plugin/provider-discovery.test.ts`
- Test: `packages/core/test/config/provider.test.ts`
- Test: `packages/core/test/model-resolver.test.ts`
- Test: `packages/core/test/variant.test.ts`
- Test: `packages/server/test/provider-probe.test.ts`

**Approach:**
- Preserve current `discover: boolean` behavior and add an explicit authoritative option. Apply its live-ID filter as the final Model transform after configured/canonical overlays, so absent static/catalog entries cannot reappear. A failed refresh after a same-process success retains that snapshot as stale; after restart, an initial failure is unavailable rather than stale.
- Include `@supercode/ai/providers/openai-compatible-responses` in generic discovery and variant protocol mapping.
- For `canonical: "openai"`, enrich exact live IDs from trusted OpenAI catalog metadata. Relate a catalog mode to a live base only when its explicit `modelID` matches; do not infer from suffixes.
- Keep Fast as a candidate until U2 records returned-tier evidence. A literal remote ID ending in `-fast` remains an ordinary provider-defined model ID.
- Authoritative providers reject absent IDs. For a non-authoritative provider, add a default-off `allowUnlistedModels` policy that requires an explicit capability/limit template; never reuse permissive `Model.Info.default()` or infer tools/context from a short inference response.
- Bound catalog response before JSON decoding to 4 MiB, at most 10,000 models, and model IDs of at most 256 UTF-8 bytes. Reject control characters and conflicting duplicates; exact duplicate IDs collapse deterministically. A hostile/oversized catalog produces a closed safe error code and retains any same-process last-good result.
- Bound catalog traffic separately from inference probes: one in flight per provider fingerprint, at most 4 catalog requests process-wide, at most 12 starts per provider per rolling 10 minutes, a 2-second request/body timeout, no immediate retry, and the next eligible scheduled/config-triggered refresh no sooner than 1 minute. Honor typed `Retry-After` up to 15 minutes. Config churn shares this budget.
- Tag every config document at load time with immutable source scope/identity and preserve field-level provenance while provider overlays fold. Treat stored Integration credentials as user-scope. Bind each resolved credential handle to the configured provider origin and provenance at activation. Credential-bearing automatic discovery/probes are enabled only when endpoint, protocol, headers/body overlays, probe policy, and credential reference all come from one trusted host scope (`well-known`, `user`, or explicit process `inline`); any project-scope or mixed-scope contribution disables automatic network use with `origin-unapproved`. Tools cannot approve or rewrite the binding.
- Use manual/no-follow redirects for credential-bearing catalog and probe requests. Map every `3xx` to a bounded closed error; never forward credentials, even to the same origin. Model IDs are body data, never path fragments.
- Separate traffic-free route validation from U2's network inference probe. Route validation resolves placement, provider policy, package/protocol, model/variant, capabilities, and limits without making a provider request.

**Execution note:** Start with discovery removal/staleness and validate-before-commit characterization tests because current behavior is additive and allows a delayed resolution failure.

**Patterns to follow:**
- `packages/core/src/plugin/provider/discovery.ts` for polling, credential resolution, last-good retention, and provider reload.
- `packages/core/src/model-resolver.ts` for the single executable route boundary.
- `packages/core/src/models-dev.ts` for trusted canonical metadata rather than string inference.

**Test scenarios:**
- Happy path: authoritative remote refresh adds newly listed IDs, removes no-longer-listed IDs, and accepts a successful empty list.
- Integration: an OpenAI-compatible Responses provider participates in discovery and resolves a discovered model through its configured package.
- Failure path: timeout, malformed response, or non-2xx refresh retains the prior inventory, marks it stale, and never exposes the credential or remote error body unbounded.
- Edge case: a configured/deprecated model absent from the authoritative list is not presented as currently deployed, while the selected removed reference remains inspectable as unavailable rather than silently changing.
- Policy: authoritative providers reject an absent ID; non-authoritative providers reject it by default and accept it only when a complete explicit safe template exists.
- Error path: an unknown named variant fails route validation and leaves the session's old selection untouched.
- Edge case: exact canonical metadata enriches a remote ID; a similar name or `-fast` suffix does not inherit OpenAI capabilities by string pattern.
- Adversarial boundary: oversized body/catalog, too many IDs, overlong/control-character IDs, duplicates, every redirect, and credential-echoing errors fail with bounded closed codes and no secret in logs/API/tool output.
- Trust boundary: a project endpoint/header/body/probe override cannot reuse a credential resolved from a more trusted user source; same-scope configured Varco activation remains valid.
- Catalog traffic: activation, one-minute schedule, and rapid config updates share the same per-provider/process concurrency and rolling-start budgets; timeout, `Retry-After`, and failure never create an immediate retry loop.

**Verification:**
- Varco can be configured locally for authoritative discovery without any repository-owned Varco endpoint/key/model list.
- The catalog accurately distinguishes current, stale-last-known, and unavailable inventory.
- Route validation succeeds or fails before the caller can publish a model-selection event.

### U2. Build location-scoped provider and model health evidence

**Goal:** Represent catalog freshness, selected-route runtime health, and service-tier proof as separate bounded advisory state shared by native tools and public clients.

**Requirements:** R3, R4, R11–R14.

**Dependencies:** U1.

**Files:**
- Create: `packages/schema/src/provider-health.ts`
- Create: `packages/core/src/provider/health.ts`
- Create: `packages/core/src/provider/health-coordinator.ts`
- Create: `packages/core/src/session/model-attempt.ts`
- Modify: `packages/schema/src/event-manifest.ts`
- Modify: `packages/schema/src/config/provider.ts`
- Modify: `packages/core/src/config/plugin/provider.ts`
- Modify: `packages/core/src/instance.ts`
- Modify: `packages/core/src/provider.ts`
- Modify: `packages/core/src/integration.ts`
- Modify: `packages/core/src/plugin/internal.ts`
- Modify: `packages/core/src/plugin/hooks.ts`
- Modify: `packages/core/src/plugin/provider/discovery.ts`
- Modify: `packages/core/src/session/model-request.ts`
- Modify: `packages/core/src/session/model-transport.ts`
- Modify: `packages/core/src/session/runner/step.ts`
- Modify: `packages/core/src/session/compaction.ts`
- Modify: `packages/core/src/session/title.ts`
- Modify: `packages/core/src/session/generate.ts`
- Modify: `packages/ai/src/protocols/openai-chat.ts`
- Modify: `packages/ai/src/protocols/open-responses.ts`
- Modify: `packages/ai/src/provider-error.ts`
- Modify: `packages/protocol/src/groups/provider.ts`
- Modify: `packages/server/src/handlers/provider.ts`
- Test: `packages/ai/test/provider/openai-compatible-chat.test.ts`
- Test: `packages/ai/test/provider/openai-compatible-responses.test.ts`
- Create/Test: `packages/core/test/provider-health.test.ts`
- Test: `packages/core/test/config/provider.test.ts`
- Test: `packages/core/test/session-runner.test.ts`
- Test: `packages/core/test/session-compact.test.ts`
- Test: `packages/server/test/provider.test.ts`
- Test: `packages/protocol/test/event.test.ts`

**Approach:**
- Keep observations Location-scoped and in memory. Store only provider/model refs, opaque non-secret configuration/physical generations, classified state, source, bounded safe code, latency, and timestamps—never prompts, response text, headers, URLs with userinfo/query, credentials, or arbitrary errors.
- Add a process-global coordinator that owns actual probe deduplication, concurrency, negative cache, and token buckets by non-secret physical-route fingerprint. Location services retain only their observations. Register the Location service in `instance.ts` and provide it to discovery/internal plugins in this unit.
- Feed catalog results from existing discovery. Add one Core-owned attempt tracker used by Session step, compaction, title, and generate calls, with one token per concrete transport send. `model-request.ts` opens HTTP only after `session.http.request`; `model-transport.ts` opens WebSocket only after the final handshake hook, closes a failed WebSocket token before HTTP fallback, and then lets the HTTP middleware open a distinct token. The outer tracker finalizes only the active concrete token from terminal stream success/error/interruption.
- Tag failures from local request/response/send/receive hooks separately and exclude them from provider health. A throwing response hook after a provider response yields no provider-health update rather than a false transport degradation. Do not infer physical-attempt health from logical Step events, and do not add Session concerns to `@supercode/ai`.
- Define two opaque values. `configurationRouteGeneration` covers Location config/provider/integration/credential/hook revision plus endpoint/package/protocol/overlays/variant settings and is available without traffic. `physicalAttemptGeneration` additionally binds the final post-hook HTTP/WebSocket destination and transport. Use process-keyed digests for final URL/header identity and retain neither inputs nor request/session body content. Fast evidence records both values; passive health is keyed by the physical value. Neither is public.
- Expose deterministic-order read leases for configuration generations from the process-global coordinator. Provider/config/integration/credential/hook invalidators take the corresponding write lease before advancing a generation. U3 holds read leases for every affected Location from final validation through Bus commit, so a route reload cannot pass a recheck and race the durable fact.
- Normalize returned `service_tier` for both OpenAI-compatible Chat and Responses at the AI boundary into one bounded tier-evidence field. Add typed safe provider error codes needed for unambiguous classification; Core never parses remote messages.
- Add a host-owned inference probe that resolves the configured route, sends a fixed non-user prompt with a minimal output cap and `store:false` where supported, and captures normalized outcome/Fast evidence. It accepts no endpoint/auth/body input and follows U1's origin policy.
- Keep reads pure. Add an explicit default-off provider health-probe policy in the provider config contract. Automatic probes originate from provider activation or selected-route changes. Requested Fast verification uses the same policy; policy-disabled verification returns a closed result without traffic or commit. Normal route validation remains traffic-free.
- Use named initial traffic policy values: one in-flight probe per physical route; at most 4 probe starts per Location and 12 per provider fingerprint per rolling hour; successful evidence is fresh for 30 minutes; negative results suppress retries for at least 5 minutes; `Retry-After` is capped at 15 minutes; one automatic retry is allowed only for typed transient failures. Budget exhaustion returns `unknown`/`degraded` with a safe retry time and does not commit a new Fast selection.
- Define the ephemeral event canonically in `provider-health.ts`, register it in `EventManifest.ServerDefinitions`, and use it only for client invalidation—not `provider.updated`, which reloads model state.
- Add one Location-scoped read-only provider-health endpoint. Probing remains an internal effect of configured activation/route mutation rather than an arbitrary public endpoint.

**Patterns to follow:**
- `packages/core/src/provider/probe.ts` for bounded timeout/error sanitization.
- `packages/core/src/instance.ts` for Location service graph ownership and `packages/core/src/models-dev.ts` for the existing process-global-node pattern.
- `packages/client/src/solid/data.ts` invalidation/coalescing patterns.
- Domain-owned ephemeral Schema events plus `packages/schema/src/event-manifest.ts` registration.

**Test scenarios:**
- Happy path: catalog success yields `reachable`; a completed selected-model request yields runtime `healthy` with source and timestamp.
- Pure reads: repeated native/API/TUI health reads never make network requests. Provider activation/route change schedules according to policy and publishes one invalidation when settled.
- Fast: Chat and Responses both lower request value `fast`; returned `fast`/`priority` verifies and permits commit, `default` marks unsupported, absent tier/policy-disabled/budget/interruption/filtering returns no evidence, typed runtime failures update runtime health only, and every non-verified outcome prevents a new commit.
- Failure classification: `401`/`403`/model-not-found are unavailable; temporary `429`, `5xx`, timeout, and network errors are degraded; billing/quota errors do not retry automatically.
- Ignored outcomes: user interruption, content filtering, and user-input validation do not degrade provider/model health.
- Privacy: the fixed synthetic request contains no session content; stored state/events/errors contain no key, header, body, prompt, response text, or credential-bearing URL.
- Physical attempts: a failed generic retry followed by success records each physical outcome correctly without inventing another durable Session event; HTTP and WebSocket hook rerouting plus HTTP fallback attribute evidence only to each concrete final physical-attempt generation across step, compaction, title, and generate calls.
- Route replacement: endpoint, credential, package, header/body overlay, hook revision, or variant-setting changes advance the configuration generation under a write lease, invalidate prior evidence, and make obsolete in-flight completion harmless.
- Transport accounting: a failed WebSocket followed by HTTP fallback closes two distinct tokens; a request/response/send/receive-hook failure does not degrade the provider; final post-hook attribution never uses the pre-hook destination.
- Process-wide rate control: twenty Locations sharing a physical provider route still use one concurrency/backoff budget; unique model IDs cannot bypass provider/location token buckets or negative caching; `Retry-After` is capped.
- Restart: health begins unknown; catalog begins unknown, then reachable on success or unavailable on an initial failure. Stale requires an earlier same-process success.

**Verification:**
- A caller can tell what was proved, by which source, and when, without mistaking catalog reachability for inference health.
- Health traffic is bounded process-wide and inspectable, and only configured provider routes with explicit automatic-probe policy receive it.

### U3. Add durable live-inherited route and theme controls

**Goal:** Validate model changes before durable commit, give children live inheritance with local override/reset/rollback, and persist one session-local requested theme without a generic settings store.

**Requirements:** R6, R7, R10, R12, R14.

**Dependencies:** U1, U2.

**Files:**
- Create: `packages/schema/src/session-self.ts`
- Modify: `packages/schema/src/session-event.ts`
- Modify: `packages/schema/src/session.ts`
- Modify: `packages/schema/src/session-transfer.ts`
- Modify: `packages/schema/src/event-manifest.ts`
- Modify: `packages/core/src/session/session.ts`
- Modify: `packages/core/src/session/projector.ts`
- Modify: `packages/core/src/session/sql.ts`
- Modify: `packages/core/src/session/store.ts`
- Modify: `packages/core/src/session/info.ts`
- Modify: `packages/core/src/session/transfer.ts`
- Modify: `packages/core/src/session/move.ts`
- Modify: `packages/core/src/session/execution.ts`
- Modify: `packages/core/src/bus.ts`
- Modify: `packages/core/src/session.ts`
- Modify: `packages/core/src/task/runner.ts`
- Modify: `packages/core/src/session/runner/llm.ts`
- Modify: `packages/core/src/session/runner/model.ts`
- Modify: `packages/protocol/src/groups/session.ts`
- Modify: `packages/server/src/handlers/session.ts`
- Generate: `packages/core/src/database/migration/`
- Generate: `packages/core/schema.json`
- Generate: `packages/core/src/database/schema.gen.ts`
- Generate: `packages/core/src/database/migration.gen.ts`
- Test: `packages/core/test/session-projector.test.ts`
- Test: `packages/core/test/session-create.test.ts`
- Test: `packages/core/test/session-prompt.test.ts`
- Test: `packages/core/test/session-orchestration.test.ts`
- Test: `packages/core/test/session-execution.test.ts`
- Test: `packages/core/test/bus.test.ts`
- Test: `packages/core/test/session-move.test.ts`
- Create/Test: `packages/core/test/session-transfer.test.ts`
- Test: `packages/server/test/session-update.test.ts`
- Test: `packages/server/test/session-fork.test.ts`

**Approach:**
- Put set/reset/rollback in the global `Session` facade and require an explicit command principal: `user` from an authenticated Server handler or `agent(callerSessionID)` from native tools. The command owns placement lookup, subtree authorization, Location provisioning, route/Fast proof, and mutation coordination. The lower Session-ID handle accepts only a validated internal command and never receives `ModelResolver`, `LocationServiceMap`, or a caller-selectable principal.
- Coordinate each route preference mutation under an ancestry-rooted lock plus persisted preference and branch-topology revisions. Resolve the candidate and affected branch, stopping traversal below any local override. Group affected sessions by Location and acquire U2 configuration-generation read leases in deterministic order. Validate the candidate in every distinct Location and, for Fast, verify every distinct resulting physical route through the shared probe coordinator; cross-Location child creation validates its inherited candidate at the destination before commit.
- Increment the topology revision for create/fork, transfer import, committed move, and any preference mutation that adds/removes an override boundary; there is no reparent operation in this slice. Before publishing, re-enumerate the affected branch and compare topology, target preference, inherited/default source, Session placement, and every validated Location's `configurationRouteGeneration` while the ancestry/read leases remain held.
- For every entry path—public set/reset/rollback, create/task override, fork snapshot, transfer import, and move destination—run U1 validation in every resulting Location and, when the resulting route is Fast, U2 policy-enabled proof. Fast evidence must bind the current configuration and physical-attempt generations. A mismatch retries once from a fresh read or returns a typed conflict; it publishes no event or imported Session.
- Keep compare-and-publish Session-specific rather than adding a general CAS framework. Extend the existing durable Bus publication with a prepare callback and typed abort channel that run under its aggregate lock and transaction; typed Session conflicts must not be converted to defects by `orDie`. Construct event data only after rereading the projected row and verifying revisions/generations. Derive the exact `previousEffective` route there and carry that irreducible prior snapshot in the fact.
- Add durable clear/reset and rollback facts; do not encode reset as a fake model ref. Project compatibility `model` plus nullable `model_local`, exact previous-effective snapshot, rollback-ready flag, and preference revision. Store theme local/previous intent as tag plus optional name so `inherit` and explicit `unset` never share a null representation. Backfill every existing non-null `model` into `model_local` so current copy-at-creation behavior does not silently become inheritance.
- An explicit tool/agent model creates a local override. Otherwise an override-free child inherits the nearest ancestor override live. Parent propagation stops at a descendant override; that descendant's override remains the source for its own override-free branch. Child reset validates and reveals the current inherited route; root reset validates the configured default. A fork becomes an independent root and snapshots the effective route as a local value.
- Persist requested theme intent as a tagged local state (`inherit`, `name`, `unset`) plus the same tagged previous-intent snapshot, rollback-ready flag, and revision. The effective requested intent is the nearest ancestor override, not the theme rendered by any TUI. Forks snapshot it as `name` or explicit `unset`. Each TUI resolves it against its local catalog; set/reset/rollback cannot promise restoration of an earlier client-only fallback.
- Version the fork durable event to include effective route and requested theme intent while retaining V2/V3 log decoders/projectors. Version Session transfer data explicitly as an independent snapshot: capture the effective route/theme intent under the ancestry lock, then acquire the destination configuration-generation lease and validate/prove the snapshot before atomically importing it as a root with local values and fresh rollback history. Current or legacy import failure creates no Session. Do not preserve a dangling parent/source relation or silently claim that live inheritance survived transfer; retain the legacy decoder but subject its resulting route to the same destination validation/Fast proof.
- At actual move-control commit, acquire the same ancestry lock/read leases, validate the current effective route and any required Fast evidence in the destination, and guard source placement/topology/preference/configuration revisions. Failure leaves the Session at its source and settles the move with a closed failure/cancellation result.
- Publish one bounded non-Session global preference invalidation after commit with source Session ID, preference revision, and changed kinds. It reaches attached clients in every affected Location; stores coalesce it and refetch visible sessions in the branch. Do not emit one durable event per derived descendant or route it as a Location-owned Session event.
- Keep current physical attempts on their resolved route. A switch/reset affects only the next logical step, matching existing safe-boundary behavior.
- Preserve the current switch endpoint and add narrow reset/rollback/theme operations plus a non-blocking wake command through Session API/Protocol, not raw event publication. Wake schedules/coalesces existing execution and returns after admission; it never joins the active Session run, so active self-resume cannot wait on itself. Every preference mutation returns exact before/after/source and a durable change identity.

**Patterns to follow:**
- Existing `session.model.selected` event/projector and nullable `session_v2.model` column.
- Existing TaskRunner precedence: explicit override, agent model, inherited parent model.
- Existing versioned fork projection that snapshots parent model/metadata/permissions.
- Existing `SessionExecution.wake`/coordinator behavior for non-blocking resume scheduling.

**Test scenarios:**
- Happy path: route validation succeeds, selection is durable, restart retains it, and the next logical step uses it while the current physical request does not change.
- Failure path: unknown provider, unusable placement, missing authoritative ID, or unknown named variant produces no model event and preserves the previous selection.
- Live inheritance: subagent, teammate, and workflow child follow the nearest ancestor route until a child sets a local override. In a root → overridden child → inheriting grandchild chain, root set/reset/rollback never crosses the child boundary; child set/reset/rollback updates the grandchild branch.
- Cross-Location inheritance: a parent mutation, moved child creation, and actual Session move validate the candidate in every affected/destination Location and atomically fail without changing placement or publishing a preference event if any destination cannot resolve it.
- Fork: a fork snapshots the effective route/requested-theme intent and does not follow later parent changes or client fallback changes.
- Reset safety: unavailable configured default or inherited/removed model fails validation and leaves the current override unchanged.
- Rollback: after parent/default changes, model rollback restores the exact prior effective route and a second rollback can swap back. Theme rollback restores the exact prior tagged intent, including explicit unset distinct from inherit, but not a former client-only fallback. Replay/restart retain both snapshots without event-log availability.
- Concurrency: parent switch concurrent with child create/reset/move/transfer, provider reload, hook registration, credential rotation, or Fast-evidence expiry either commits one fully validated route or returns a typed conflict. Ancestry locks, topology/placement revisions, configuration-generation read leases, and typed Bus aborts prevent stale proof, skipped Locations, and wrong rollback predecessors.
- Fast: every API/native/create/task/fork/move path that would newly persist or expose Fast in a new placement requires current policy-enabled evidence for every distinct resulting route; downgrade, absent evidence, disabled policy, exhausted budget, failure, or generation mismatch produces no event or move.
- Theme: the tagged intent is durable; its TUI application is a non-global override. Nearest-override inheritance/reset is live, explicit unset survives rollback/fork/transfer, and unknown names visibly fall back without changing global config.
- Replay/migration/transfer: generated columns backfill `model_local = model` for existing non-null rows; tagged theme state distinguishes inherit/unset; V2/V3 fork events still replay; current forks include theme intent; current and legacy transfer imports validate/prove the destination route before creating an independent local snapshot root with fresh rollback state. Unresolvable, unverified-Fast, or generation-conflicted import leaves no Session row/event/messages.
- Invalidation: one parent event updates derived descendants and one global ephemeral invalidation makes active affected children in same and different Locations refetch without per-descendant durable events.
- Move: destination validation succeeds before placement changes; unavailable route, stale generation, concurrent parent mutation, or Fast-proof failure leaves source placement intact and returns a closed move result.
- Wake: idle queued work starts through the non-blocking command; active self-wake coalesces and returns; unknown and agent-unauthorized targets share one closed error.
- Removal: if authoritative discovery later removes the selected model, Session state retains the explicit ref and reports unavailable until rerouted/reset; it never silently selects another model.
- Contract: generated event/API schemas omit undefined optionals and preserve current public schema identifiers.

**Verification:**
- No successful API, native-tool, creation, task, fork, transfer, or move mutation can commit/expose a route unresolvable in any affected/destination Location or Fast evidence from an obsolete generation.
- Nearest-override inheritance, tri-state theme intent, exact rollback, fork compatibility, independent-snapshot transfer, and guarded movement remain deterministic across replay and restart; migration is generated with `bun run migration` from `packages/core` and manually includes the explicit local-model backfill before generated artifacts are accepted.

### U4. Add bounded native self-management tools

**Goal:** Give the invoking agent atomic, discoverable primitives for bounded self inspection, route/theme control, descendant execution, pending operational prompts, and context inspection/compaction using existing domain owners.

**Requirements:** R5–R11, R14.

**Dependencies:** U2, U3.

**Files:**
- Create: `packages/core/src/session/operational.ts`
- Modify: `packages/core/src/session/inbox.ts`
- Modify: `packages/core/src/session/session.ts`
- Modify: `packages/core/src/session/run-coordinator.ts`
- Modify: `packages/core/src/tool/plugin/supercode.ts`
- Test: `packages/core/test/tool-supercode.test.ts`
- Test: `packages/core/test/session-prompt.test.ts`
- Test: `packages/core/test/session-context-breakdown.test.ts`
- Test: `packages/core/test/session-compact.test.ts`
- Test: `packages/core/test/session-execution.test.ts`
- Test: `packages/core/test/session-run-coordinator.test.ts`

**Approach:**
- Add explicit primitives under the existing namespace: `self_get`; `model_set`, `model_reset`, `model_rollback`; `theme_set`, `theme_reset`, `theme_rollback`; `operational_list`, `operational_add`, `operational_set_delivery`, `operational_cancel`; `context_get`, `context_compact`; and `session_interrupt`, `session_resume`. Keep `models` as search and enrich its safe projection with freshness/health.
- Construct the agent principal from immutable tool execution context; it is not an input field. Every mutation and detailed read takes an optional target defaulting to `context.sessionID`, then delegates to U3 commands with that principal. Existing `session_list`/`session_read` adopt the same caller-rooted rule; `operational_list` and `context_get` can inspect an authorized descendant. Paginate `session_list` with default 50/max 100 and include each entry's bounded active/idle/parked execution summary. Paginate `operational_list` with default 25/max 100 and cap its serialized payload at 256 KiB with cursor/truncated metadata. Nonexistent, ancestor, sibling, and foreign targets return the same failure.
- `self_get` is summary-sized: current session; total descendant count (not the full tree); current/default/inherited/local route and theme source; first 10 pending operational prompts plus total/bytes/truncated; fixed-size context categories; current route/catalog health; and at most 50 safe setting entries plus omitted count/truncated. Detailed tree, model, and prompt data stays in paginated tools.
- A safe setting entry is closed: logical path; source scope (`well-known`, `user`, `project`, `inline`, `session`, or `default`) without source filesystem path; mutability; and either an allowlisted JSON value or typed redaction reason. Allowlist app version/channel, current/default agent and model refs/tiers, compaction/retry/step/subagent policy, theme name/intent, enabled tool names, permission action/count summaries, and provider identity/connectivity. Headers, bodies, unknown provider settings, credentials, URL userinfo/query, environment values, and resource strings expose group/key names only.
- Route/theme tools delegate to U3 and return durable change identity, before/after/source, next-step semantics, and validation/evidence state. Any resulting Fast route commits only under the U2 transition table, not only through `model_set`.
- Keep a narrow Core operational-prompt guard beside Session inbox admission. It owns an internal-only marker capability, caller/target budget keys, pending/count/byte checks, low-disk checks, and rolling in-memory token buckets; the final pending check and admission share the existing per-Session serialized transaction. Generic Core/Protocol `session.synthetic` rejects the reserved metadata shape, so public arbitrary metadata cannot impersonate operational work or bypass bounds. It adds no table, scheduler, or completion lifecycle.
- Operational tools are thin adapters over that guard and existing `Session.synthetic`/inbox update/cancel, using `description` as the label and reserved tool-owned metadata as the discriminator/owner. They may mutate only marked operational prompts, never user items or unrelated controls.
- `operational_add` requires a stable logical idempotency key. Derive a domain-separated message ID from target session plus key; same ID/same type/same payload is idempotent, while same key/different payload conflicts. Do not claim deduplication if a model invents a new key.
- Persist only the existing `queue | steer` delivery values. Park is the action that sets `queue` with `resume:false`; listing derives `parked` when queued work belongs to an idle/terminally stopped Session. Parking cannot retract a wake already recorded for active work. Steer changes delivery and invokes the non-blocking wake command. Listing reports only honest `pending`/`delivered` lifecycle; delivery is not called completion.
- Apply safety backpressure without a lifetime autonomy cap: per target, label ≤120 UTF-8 bytes, prompt ≤16 KiB, logical idempotency key ≤128 UTF-8 bytes, requested theme name ≤128 UTF-8 bytes, model ID ≤256 UTF-8 bytes, and variant name ≤128 UTF-8 bytes. Allow at most 100 pending operational prompts and 256 KiB pending text; calls admit one prompt at a time.
- Add process-global rolling agent-work budgets: per target, admit at most 256 KiB of operational prompt text per 10 minutes and at most 4 compaction requests per hour with one in flight; per caller-rooted subtree, start at most 20 agent-requested wake transitions per 10 minutes across Locations. Reject new agent-originated operational/compaction durable admission when the database volume reports less than 64 MiB free. Return a safe retry time; user prompts, authenticated user actions, and existing recovery remain governed by their current explicit paths. Restart begins a fresh rate window, while durable pending bounds still apply. Once windows/backlog drain, work may continue indefinitely.
- `context_get` returns the existing estimated breakdown plus at most 10 recent compaction operations, or one requested operation ID. Derive queued from inbox, running/completed/failed from compaction messages, and interrupted from either `aborted` or `compaction.interrupted`; restart-orphan cleanup remains distinguishable. `context_compact` returns the operation ID and never edits messages.
- Extend coordinator wake with an atomic optional start guard and `started | coalesced | denied` result. The operational guard consumes a wake token only inside the idle→active transition; an already-active wake coalesces without cost, while denial leaves admitted work queued/parked. Execution interrupt delegates to existing process-local ownership. `session_resume` calls this non-blocking guarded wake rather than the join-style `Session.resume`; interrupt of a known idle/unowned descendant remains a no-op and no path invents exactly-once behavior.
- Extend the existing Session context hook with a ≤1 KiB status block at each logical-step boundary: effective route/source, health age, context pressure, pending/parked counts, execution state, and concise names of the management primitives. Inject values, not complete queues/settings/paths/secrets.
- Preserve interruption and defects; map only expected typed domain failures to `ToolFailure`. Remote/provider causes become closed codes and curated messages before reaching durable content or structured logs.

**Patterns to follow:**
- Existing `session_list`, `session_read`, and `models` schemas and pagination style, with authorization narrowed to the caller-rooted subtree.
- Core tool leaf authorization/output rules in `packages/core/src/tool/AGENTS.md`.
- `Session.synthetic`, inbox update/cancel, and compaction APIs rather than direct SQL/projection access.

**Test scenarios:**
- Self snapshot: exact caps/truncated/count fields hold for descendants, settings, and prompts; installation identity, route/theme sources, default route, context estimate, catalog freshness, and health are present while every credential/header/body/substitution/URL secret/path/PID/temp value is absent.
- Authorization: a caller can read/mutate self and descendants; ancestor, sibling, unrelated, and nonexistent targets are indistinguishable. Parent interrupt/resume reaches a child; a child cannot target its parent; no schema input can supply a user or alternate agent principal.
- Read parity: a parent can target a descendant with prompt/context reads, see bounded execution state in `session_list`, page operational prompts within the 256 KiB output cap, and query a returned compaction operation ID through completion or interruption.
- Model/theme: set/reset/rollback return exact diffs; invalid route/Fast evidence leaves prior selection; live inheritance changes before local override and stops afterward; unknown theme records intent and attached TUI fallback without global config writes.
- Operational prompts: two labeled items remain synthetic/system-role, FIFO, and never user-authored. List, steer, park, and cancel work only while pending and only for reserved ownership.
- Parking: adding or changing to `queue` with `resume:false` while idle derives `parked` and leaves the prompt pending until explicit steer/resume; parking after a wake does not claim to cancel active execution.
- Idempotency/capacity: same key/payload admits once across a retried invocation; same key/different payload conflicts; identifier, pending, list-output, rolling admission/wake/compaction, in-flight, and low-disk bounds return backpressure without corrupting work and admit again after recovery/window drain. Concurrent wake calls atomically report started/coalesced/denied and consume only actual starts.
- Ownership: generic synthetic admission rejects reserved operational metadata; only the internal capability marks a prompt, and user/client metadata cannot make an item appear in or become mutable through operational tools.
- Recovery: restart resumes a still-claimed execution; after an unclaimed/terminal failure, queued work remains visible and derives parked while steer work remains visible/pending until explicit resume/reroute. No test claims that a different logical key deduplicates.
- Context: each queued/running/completed/failed/interrupted compaction state is queryable by operation ID and derived from its named existing source; live user abort and restart-orphan cleanup are tested separately; active history changes while the complete transcript remains readable.
- Resume: idle work wakes, active self-resume returns without joining itself, and unknown/unauthorized targets use the same closed error.
- Dynamic status: subsequent logical steps reflect route, health, compaction, queue, and execution changes within the 1 KiB hook; unchanged status remains bounded and no secret/path enters the prompt.
- Error boundary: secret-shaped nested provider errors never enter durable tool content, Session events, API errors, or captured structured logs.

**Verification:**
- Every new tool is an atomic, typed, bounded adapter over an existing Core owner or the new health service.
- Agent-visible and durable tool output cannot contain raw configuration/provider secrets.

### U5. Generate public clients and add TUI parity

**Goal:** Surface route/theme state, health/freshness, pending operational prompts, and execution controls through generated clients and existing TUI surfaces without adding a general administration UI.

**Requirements:** R1, R4, R7–R14.

**Dependencies:** U2, U3, U4.

**Files:**
- Regenerate: `packages/client/src/effect/generated/`
- Regenerate: `packages/client/src/promise/generated/`
- Modify: `packages/client/src/effect/api/api.ts`
- Modify: `packages/client/src/solid/data.ts`
- Modify: `packages/tui/src/context/local.tsx`
- Modify: `packages/tui/src/context/theme.tsx`
- Modify: `packages/tui/src/component/dialog-model.tsx`
- Modify: `packages/tui/src/component/settings/server-model-list.tsx`
- Modify: `packages/tui/src/component/settings/providers/tab.tsx`
- Modify: `packages/tui/src/routes/session/index.tsx`
- Modify: `README.md`
- Test: `packages/client/test/effect.test.ts`
- Test: `packages/client/test/promise.test.ts`
- Test: `packages/client/test/solid-data.test.ts`
- Test: `packages/server/test/auth.test.ts`
- Test: `packages/tui/test/component/settings-providers.test.tsx`
- Create/Test: `packages/tui/test/component/dialog-model-health.test.tsx`
- Create/Test: `packages/tui/test/session-operational-prompts.test.tsx`
- Create/Test: `packages/tui/test/context/session-theme.test.tsx`

**Approach:**
- Regenerate after Protocol changes; do not hand-edit generated clients.
- Server handlers construct the authenticated local-user principal; no request field may select a principal. Native tools continue to call Core with their agent principal and do not receive the Client/server credential. Add a narrow non-blocking resume endpoint rather than exposing the join-style runner API.
- Keep operational admission agent-only in this slice: Protocol/TUI can list, cancel, steer/park, interrupt, and resume marked prompts but cannot create one or supply the reserved marker. Authenticated user resume/manual compaction are explicit user actions and do not consume autonomous-agent rolling budgets; ordinary user prompts retain existing behavior.
- Add Location-scoped health data plus health and global Session preference invalidation to the existing Solid data owner. Fetches coalesce and remain pure; one global branch invalidation refetches visible affected Sessions in same or different Locations without a per-descendant event or provider reload. Only U2's configured activation/route triggers may make probe traffic.
- In model lists, retain normal naming and add compact catalog, runtime, and Fast status/freshness text. Unknown is neutral; degraded/unavailable use feedback roles; no raw hue or unrelated token.
- Keep a selected model that disappears from authoritative discovery visible as selected-but-unavailable until the user or agent explicitly reroutes/resets it.
- Update `local.tsx` so an unavailable durable selection remains the session's explicit current value while `available()` is false; do not silently fall back before the picker can render it.
- Treat a composer model draft and the durable Session selection as distinct visible state. If an agent changes the durable route while a draft exists, show both and require explicit submission to override; never silently present the draft as current.
- Add a configured-provider “use model ID” action only when non-authoritative unlisted policy/template permits it; use the same route validation as native tools.
- Extend the pending-work display to include only internally marked operational synthetic items, labeled agent-created with `queue | steer` delivery and a derived parked badge only for idle queued work. Pending steer on a stopped Session remains pending rather than parked. Provide cancel, steer/park, interrupt, and non-blocking resume actions through the same Client operations; unrelated synthetic messages remain transcript content only.
- Apply the active session's effective requested-theme intent through a Theme-context override that never writes global config. `name` requests that theme, while explicit `unset` uses the local configured fallback and remains distinct from `inherit`; missing names visibly fall back. Changing sessions restores each durable intent.
- Show provider catalog freshness separately from runtime model health so a reachable catalog is not rendered as a healthy model.
- Document authoritative discovery, same-process stale semantics, automatic-probe opt-in/quota/privacy, safe unlisted policy, and Varco's local-only configuration.

**Patterns to follow:**
- Existing generated Client workflow in `packages/client/script/build.ts`.
- Existing location model/provider stores and event invalidation in `packages/client/src/solid/data.ts`.
- Existing model picker/provider settings composition; do not introduce a standalone health dashboard.
- TUI semantic token rules in root `AGENTS.md`.

**Test scenarios:**
- Generated contract: Effect and Promise clients expose health, set/reset/rollback, theme intent, non-blocking execution controls, and operational-prompt list/update/cancel operations—but no operational admission—with the same canonical schemas.
- Principal boundary: authenticated user endpoints can control visible local Sessions, agent principals remain subtree-bound in Core, and request bodies cannot select/escalate either principal.
- TUI model list: healthy, checking, degraded, unavailable, unknown, stale catalog, and Fast verified/unsupported states render distinctly and accessibly without changing normal sort semantics.
- Provider list: catalog reachable/stale/unavailable is separate from selected-model runtime health.
- Selected removal: a no-longer-discovered selected model remains explicit and resettable rather than disappearing from current state.
- Composer conflict: an agent route change does not leave a stale draft looking current; explicit user submission remains the only action that replaces the durable route with the draft.
- Queue: pending operational prompts render with agent label/delivery and honest derived parked state, and support cancel/steer/park; interrupt/resume targets the owning session. Unrelated or delivered synthetic messages do not appear as pending prompts.
- Theme: inherit/name/explicit-unset resolves as U3 defines across self/parent/fork/transfer/rollback, switching sessions changes only the local ambient surface, and unavailable names show fallback without global persistence.
- Invalidation: health events update the affected Location without a provider/model reload loop; one global parent preference event refreshes active affected children in the same and another Location; neither path causes render-triggered network probes or request storms.
- Documentation: examples contain no real Varco endpoint/key and distinguish free catalog checks from quota-consuming inference/Fast checks.

**Verification:**
- The TUI obtains every new server state/action through Client and preserves current provider-connection and prompt interactions.
- Agent and user see the same health/freshness meaning even though their presentations differ.

---

## System-Wide Impact

- **Interaction graph:** trusted provider configuration activates discovery/optional probes; discovery updates catalog/freshness; global Session commands validate every affected Location and Fast evidence under revision/generation preconditions; Session facts/projectors maintain nearest-override inheritance and rollback; inbox admission drives bounded pending operational prompts; post-hook physical attempt trackers update health; domain events invalidate Client state; TUI renders projections/theme intent.
- **Error propagation:** discovery errors retain only same-process stale inventory; route/proof/conflict errors prevent durable selection; typed physical-attempt errors update advisory health; terminal execution errors derive parked status for later queued prompts; native tools expose closed errors without raw provider causes.
- **State lifecycle risks:** catalog freshness/health are ephemeral while route/theme-intent/prompt/context facts are durable. Replay must not recreate probes; restart begins catalog/health unknown; mutation facts carry prior snapshots; projection replay reconstructs local overrides and derived branch values; transfer/fork schemas preserve their explicit semantics.
- **API surface parity:** Core owns behavior; Protocol/Server expose read health plus route/theme/execution/operational controls needed by Client/TUI; native tools call Core directly rather than looping through HTTP.
- **Integration coverage:** tests cross discovery → final catalog filter → multi-Location validation/Fast proof → guarded Session commit/projection; post-hook HTTP/WebSocket attempt → route-generated health; inbox admission/rate limits → recovery/derived parking; and health/preference events → Solid invalidation → TUI rendering.
- **Unchanged invariants:** TUI remains Client-only; provider endpoints/credentials remain configuration-owned; durable transcript is immutable; native tool registration remains Location-owned while cross-Location targeting goes through the global Session facade; sessions remain locally coordinated and at-least-once across crash recovery.

---

## Risks & Dependencies

| Risk | Mitigation |
|---|---|
| Automatic inference probes spend quota or hit retention policies | Default them off per provider, require the same policy for Fast selection, trigger only on activation/route change, use fixed non-user content and minimal output, expose source/time, document that `store:false` cannot guarantee third-party retention, and enforce process-global budgets/backoff |
| `/models` permissions differ from inference permissions | Keep catalog and runtime state separate; allow an unavailable catalog alongside observed healthy inference and vice versa |
| Authoritative refresh removes a currently selected model | Preserve the explicit selection as unavailable; never silently reroute; let agent/user reset or select another route |
| Fast is accepted but downgraded | Inspect returned tier; only verified returned evidence counts, and evidence decays |
| Unlisted IDs lack trustworthy capabilities/limits | Disallow them for authoritative providers; require explicit policy and complete safe template elsewhere; never infer from a short probe |
| Config precedence exfiltrates a user credential | Bind automatic credential-bearing traffic to one trusted provider configuration scope/origin; reject project-scope route composition and all redirects with a closed error |
| Tool/API/log output persists a secret | Structural allowlist before serialization, closed error codes without raw causes, no-follow credential policy, process-keyed non-public route generations, and adversarial nested header/body/URL/substitution/log tests |
| Self-queued work loops or fills storage indefinitely | Preserve no lifetime/product cap while bounding identifiers, pending items/bytes, rolling admission/wake/compaction rates, one admission per call, one compaction in flight, and low-disk writes; make every prompt visible/cancellable and subject to existing provider, permission, interrupt, and step controls |
| Concurrent UI and agent selections conflict | Durable Session selection is authoritative; display an unsent draft separately and require explicit submission before it becomes durable |
| Live inheritance crosses override or Location boundaries incorrectly | Stop traversal at the first override, validate every affected Location, guard commit revisions/generations, show route source, and keep forks as snapshots |
| Theme intent is unavailable in an attached client | Keep the requested intent durable, visibly fall back locally, define rollback/fork over intent rather than rendered fallback, and never claim server-side acknowledgement |
| Agent calls user-wide Session routes | Require non-forgeable Core command principals, build the user principal only in authenticated Server handlers, and keep native tools on direct agent-principal Core calls |
| Health events trigger catalog reload loops | Use a distinct ephemeral event and narrow Client invalidation; never publish `provider.updated` for status-only changes |

---

## Documentation / Operational Notes

- Update `README.md` provider configuration documentation to describe remote `discover`, authoritative mode, same-process stale-last-known behavior, safe unlisted policy, and catalog/runtime/Fast distinctions.
- Document that automatic inference/Fast checks are default-off per provider, require one trusted host configuration scope, use a fixed synthetic prompt, may consume quota, never include session content, do not follow redirects, and remain advisory.
- Varco activation is a trusted local user/explicit-inline configuration change after the feature exists: keep its existing endpoint/credential in one source, select authoritative discovery, and remove or stop relying on the static model inventory. Do not commit the local provider or service credential files.
- Run focused tests from each affected package, regenerate from `packages/client`, run affected package typechecks, then use root `bun run check` as the canonical full verification.

### Implementation Verification Sequence

1. From `packages/ai`, run the two OpenAI-compatible provider test files listed in U2, then `bun typecheck`.
2. From `packages/core`, run `bun run migration`; inspect the generated migration for the explicit `model_local = model` backfill; run the focused config, discovery, resolver, health, Bus, Session, transfer, context, execution, and native-tool tests listed in U1–U4; then run `bun typecheck`.
3. From `packages/protocol`, run `bun test test/event.test.ts` and `bun typecheck`. From `packages/server`, run the provider, Session update/fork, and auth tests listed above, then `bun typecheck`.
4. After all public Protocol shapes settle, run `bun run generate` from `packages/client`; inspect the Effect and Promise generated diffs, run the three listed Client tests, then `bun typecheck`.
5. From `packages/tui`, run the listed provider/model/operational-prompt/theme tests and `bun typecheck`. Verify both built-in light/dark themes and custom-theme fallback for all new semantic feedback states.
6. From the repository root, run `bun run check` and `git diff --check`. Confirm no endpoint, credential, Varco local config, generated artifact edited by hand, or unrelated schema change entered the diff.

---

## Sources & References

- Root repository constraints: `AGENTS.md`
- Schema constraints: `packages/schema/AGENTS.md`
- Core tool constraints: `packages/core/src/tool/AGENTS.md`
- Provider discovery: `packages/core/src/plugin/provider/discovery.ts`
- Provider catalog probe: `packages/core/src/provider/probe.ts`
- Session core: `specs/v2/session.md`
- Session architecture: `docs/architecture.md`
- OpenAI model listing: <https://developers.openai.com/api/reference/resources/models/methods/list>
- OpenAI Fast mode: <https://developers.openai.com/api/docs/guides/fast-mode>
