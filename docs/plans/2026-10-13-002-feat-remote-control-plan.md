---
title: Remote Control — Web and Mobile Clients for Supercode Machines
type: feat
status: active
date: 2026-10-13
---

# Remote Control — Web and Mobile Clients for Supercode Machines

## Summary

Build a control plane, a machine-side connector, and one universal app (web + installable iOS/Android) that lets an account see its paired machines, pick a workspace, drive real Supercode sessions, answer approvals, review diffs and reconnect to work that never left the host. Local execution stays authoritative: the connector replays the same local API the TUI uses, so remote clients cannot bypass local policy, and closing a remote client never stops local work.

Nineteen implementation units across five phases. The first end-to-end acceptance test runs against a real Coolify deployment with two paired machines and two accounts.

---

## Problem Frame

Supercode today has exactly one interface: a TUI bound to a server on the same machine (`docs/architecture.md`). The server binds `127.0.0.1` by default (`packages/cli/src/server-process.ts`, `packages/server/src/process.ts`) and the README's security section says that if you bind it elsewhere you should "treat the port as a remote shell" (`README.md`). So the only way to reach a running session from another device today is to expose a shell-equivalent API — which is not a product.

Meanwhile the substrate for a real remote product is already in the repository and unused by any client: a durable per-session message history with its own sequence and cursor pagination (`packages/core/src/session/store.ts`, `packages/protocol/src/groups/message.ts`), a durable per-session event log with sequence numbers and a replay watermark (`packages/schema/src/event-log.ts`, `packages/core/src/bus.ts`), structured turn diffs (`session.diff`), durable prompt admission with idempotent inbox IDs (`packages/schema/src/session-inbox.ts`), server-owned pending approvals (`packages/core/src/permission.ts`), and a generated, browser-clean typed client (`packages/client/test/import-boundaries.test.ts` bundles `@supercode/client` with `--target=browser`).

The gap is not capability. It is identity (no accounts, no machines, no tenants), connectivity (no outbound machine link), a second client surface (no web, no mobile — both were deliberately removed, see `docs/upstream.md`), and deployment (no container, no compose, no hosting convention anywhere in the repo).

---

## Assumptions

*This plan was authored from a written brief without a synchronous question round. The items below are agent bets that fill gaps the brief left open. Each is reversible, and the load-bearing ones (A1, A2, A4, A5, A6) reappear in "Decisions Requiring Review".*

- A1. **The control plane is a new, separately deployed service**, not a mode of the local Supercode server. Reversible: the connector's contract is the same either way; only the process boundary moves.
- A2. **Trusted relay for the first release.** The control plane can read content in transit; it does not store message bodies, tool output or diffs. An end-to-end-encrypted mode is reserved in the envelope, not built. Reversible but expensive — see D6.
- A3. **Email + password accounts** for the first release, with OIDC deferred. Reversible but not free: retrofitting an identity provider touches the login flow, the device model and the audit trail (see Decisions Requiring Review #5).
- A4. **One universal Expo app** produces the web build and both native builds, with a shared component layer that has no Expo or DOM dependency so a Vite web shell can replace the web build later without touching the data layer. Reversible by design.
- A5. **Android and iOS ship together.** No platform is deferred; the plan assumes a paid Apple Developer account for signing and an FCM project for Android push.
- A6. **The connector runs as a separate process on the user's machine**, started explicitly, not embedded in the server. Reversible: it is a client of the local server either way.
- A7. **Coolify's default reverse proxy (Traefik) is assumed to work for WebSocket upgrades** subject to the verification listed in the deployment section; long-lived connection settings are configured explicitly rather than assumed.
- A8. **MVP is single-member accounts** (one human per account) while the schema is multi-tenant from the first migration. No team UI is built.

---

## Requirements

### Product scope

- R1. An account can pair one or more machines; a paired machine is listed, named, and shows online/offline state in every client.
- R2. A machine exposes its workspaces and its sessions to the account that paired it. A "workspace" in the product is a **location** — a directory the machine can run a session in — presented as a project (repository) with its worktrees and any plain directories, which is what the machine's own `project.list`, `worktree.list` and session locations describe. It is deliberately *not* the repository's `Workspace` type, which is an unused provider-backed sandbox with no registered drivers.
- R3. A client can start a new session in a chosen workspace, continue an existing session, and stop running work.
- R4. A client can send prompts and watch live agent activity: assistant output, tool calls and their output, subagent and workflow rows, and status transitions.
- R5. A client can review the file changes a turn produced, per file, without downloading the repository.
- R6. A client can see and answer pending approval requests; the answer is applied by the machine, and local permission policy is never widened by a remote client.
- R7. Two clients on the same session both see live state; a client that disconnects and returns recovers the session without losing or replaying work incorrectly.
- R8. Closing or losing a client, the control plane, or the network never stops local execution.

### Delivery constraints

- R9. The first release ships a web app and an installable mobile app (iOS and Android) that use the same deployed backend.
- R10. Mobile handles app suspension, network switching, secure credential storage, and push notifications for approvals and completion; opening a notification routes to the relevant session; notification payloads carry no session content by default.
- R11. Desktop-native and TUI clients are out of scope for this release. (A desktop client is planned separately in `docs/plans/2026-10-16-001-feat-supercode-gui-monocode-fork-plan.md`; that work does not change this plan's scope.)
- R12. The backend deploys on Coolify as a single-host Docker Compose application with Postgres, HTTPS, migrations, backups, a tested restore, health checks, and a rollback path.
- R13. Account and tenant isolation is enforced from the first migration even though the first deployment is small.

### Reliability and safety

- R14. No command is promised exactly-once across crashes. Commands carry idempotency keys; duplicate delivery returns the recorded outcome; an outcome that cannot be known is surfaced as unknown rather than retried blindly.
- R15. Approvals answered by two clients resolve once; the loser is told the request is already resolved, not silently ignored.
- R16. Session state is ordered and replayed from a durable anchor; an anchor the machine can no longer serve produces an explicit resync, never a silent gap.
- R17. Revoking a machine credential terminates its connection and every client stream for that machine, while local sessions keep running.
- R18. A control-plane outage does not stop local execution; the connector buffers locally and replays on reconnect under an explicit retention policy.

### Repository constraints

- R19. Dependency direction is preserved: schema → core/protocol → server; client depends only on schema and protocol; the TUI talks to the server only through client (`AGENTS.md`, `docs/architecture.md`).
- R20. Changing the public Protocol or Server `HttpApi` is followed by `bun run generate` from `packages/client`; generated files are never edited by hand.
- R21. No runtime calls to Anomaly/OpenCode-operated services; no dependency on OpenCode upstream behavior that this fork does not implement.
- R22. `bun run check` stays green at the repository root.

*R21 and R22 are repo-wide constraints rather than features. They are verified by the boundary and check steps in U1, U6 and U17 rather than owned by a single unit.*

---

## Scope Boundaries

**In scope**

- Control plane: accounts, machine pairing, machine registry, workspace/session index, relay, notifications, audit.
- Machine connector: outbound link, local-server client, replay anchors, dedupe, policy boundary.
- Web app and installable mobile app (iOS + Android) from one universal codebase.
- Coolify deployment: images, compose, Postgres, migrations, backups, restore, rollback, staging/production split.
- The acceptance tests listed under R14–R18 and the two-machine/two-account deployment acceptance.

### Deferred to Follow-Up Work

- **End-to-end encryption** of session content between machine and client. The envelope reserves the fields (D6); the mode is not built. A separate plan.
- **OIDC / SSO** login and team accounts with per-workspace grants. The schema carries `account_id` and a `grant` table so this is additive.
- **Web Push** for browsers. Mobile push ships first; the same notification fan-out feeds Web Push later.
- **Search across machines.** Not in the MVP at all. The session list's existing `search` query is per-machine and is surfaced as-is; a cross-machine search would require the control plane to index content, which D6 forbids.
- **Session migration between machines**, automatic cross-machine scheduling, and coordinated multi-machine agent runs. These stay out until the single-machine path is proven.
- **A separate web shell (Vite + React)** replacing the universal web build. Only built if the universal web output proves insufficient; the shared layer is designed so this is a shell swap.

### Outside this product's identity

- A remote terminal, screen-sharing tool or generic SSH dashboard. The product surfaces Supercode sessions, not a shell.
- A cloud execution product. Sessions run on the user's machine; there is no hosted VM or sandbox.
- A second control plane protocol that duplicates the local server's API surface. The remote protocol is deliberately narrow (see D3).
- Reintroducing the removed desktop app, hosted console, or upstream distribution surfaces (`docs/upstream.md`).

---

## Existing-Code Audit

Every claim below was verified against the working tree on branch `tui-chrome-cut`. "Absent" means a repository-wide search found nothing.

### Implemented

| Area | What exists | Where |
| --- | --- | --- |
| Server lifecycle | `supercode serve` with `--hostname`, `--port`, `--cors`, `--service`, `--stdio`; default bind `127.0.0.1`; port auto-increments from 4096 when unset; one exclusive database lock per process | `packages/cli/src/commands/commands.ts`, `packages/cli/src/server-process.ts`, `packages/server/src/process.ts` |
| Readiness state | Four-state machine `starting → ready → stopping → failed`; non-ready requests get an unavailable response; `GET /api/info` is the probe | `packages/server/src/service-status.ts`, `packages/server/src/process.ts` (`dispatch`) |
| Background service | Registration file `$XDG_STATE_HOME/supercode/service*.json` mode 0600 carrying `{id, version, url, pid, password}`; client discovery, incumbent detection, spawn | `packages/cli/src/services/service-registration.ts`, `packages/client/src/effect/service.ts`, `packages/client/src/promise/service.ts` |
| Typed HTTP API | 35 `HttpApiGroup`s composed into `HttpApi` named `"server"`. OpenAPI annotations are thorough but not universal — `persistent-pty.ts` and `orchestration.ts` annotate only some endpoints | `packages/protocol/src/api.ts`, `packages/protocol/src/groups/*.ts` |
| Client codegen | `@supercode/httpapi-codegen` emits a fetch-based promise client and an Effect client from `ClientApi`; generated files are checked in and diff-verified in CI | `packages/httpapi-codegen/src/index.ts`, `packages/protocol/src/client.ts`, `packages/client/script/build.ts`, `.github/workflows/test.yml` |
| Browser-clean client | `@supercode/client` `.` / `./promise` / `./solid` / `./effect` bundle with `--target=browser` and pull in no core/server code; only `./service` and `./effect/service` are Node-bound | `packages/client/test/import-boundaries.test.ts`, `packages/client/package.json` |
| Volatile event stream | `GET /api/event` SSE over all locations; frames are `data: {json}`; per-subscriber dropping queue of 4096; overflow fails the stream; documented as volatile | `packages/server/src/event-feed.ts`, `packages/protocol/src/groups/event.ts` |
| Durable event log | Per-aggregate `seq`, durable envelope `{aggregateID, seq, version}`, replay-to-live watermark `log.synced`, divergence detection on replay; sequence rows are always written | `packages/schema/src/event.ts`, `packages/schema/src/event-log.ts`, `packages/core/src/bus.ts` |
| Event payload persistence | **Off in production.** `Bus.configured({persist})` gates the raw `event` payload rows, and the CLI-managed server never passes `options.events.persist`, so `session.log` returns only the `log.synced` watermark with no historical payloads | `packages/core/src/bus.ts`, `packages/server/src/routes.ts`, `packages/cli/src/server-process.ts` |
| Session log endpoint | `GET /api/experimental/session/:id/log` with `after` (exclusive `Event.Seq`) and `follow`; correct by construction, empty of history in a default deployment (see above) | `packages/protocol/src/groups/session.ts` |
| Message read model | `session_message` rows carry a per-session `seq` with a unique `(session_id, seq)` index; `GET /api/session/:id/message` is cursor-paginated (`cursor`, `limit`, `order`) and resolves the cursor to a `seq` anchor. This is the durable, queryable history the TUI already rehydrates from | `packages/core/src/session/sql.ts`, `packages/core/src/session/store.ts`, `packages/protocol/src/groups/message.ts` |
| Sessions and execution | Durable prompt admission through `session_inbox`, process-global `SessionExecution` + `SessionRunCoordinator`, write-ahead execution claim, restart recovery, one `llm.stream` per attempt | `packages/core/src/session/execution.ts`, `packages/core/src/session/run-coordinator.ts`, `packages/core/src/session/execution/restart.ts`, `packages/core/src/session/runner/*` |
| Interrupt | `POST /api/session/:id/interrupt` returns `interrupted: false` for an idle no-op; `resume=true` resumes steering input | `packages/protocol/src/groups/session.ts`, `packages/core/src/session/execution.ts` |
| Session identity and status | `Session.Info` carries `parentID`, `projectID`, `outcome` (`succeeded \| failed \| interrupted`), `time.{created,updated,idle,viewed,archived}`, `title`, `location`, `resume` | `packages/schema/src/session.ts` |
| Approvals | Server-owned pending `Permission.Request` with `reply` of `once \| always \| reject`; pending state is an in-memory `Map` with a `Deferred` per request | `packages/core/src/permission.ts`, `packages/protocol/src/groups/permission.ts`, `packages/schema/src/permission.ts` |
| Approval reachability in this fork | **`ask` can only be produced by a plugin `permission.evaluate` hook.** `evaluateInput` checks `deny` first, then calls the hook with `effect: "allow"` as the default and returns whatever the hook decides (`packages/core/src/permission.ts`). The documented divergence is deliberate (`docs/upstream.md`: "Permission evaluates every rule that resolves to `ask` as `allow` for all sessions and `deny` still wins; only a plugin `permission.evaluate` hook can still set `ask`"). A deployment that wants remote approvals must configure such a hook. | `packages/core/src/permission.ts`, `docs/upstream.md` |
| Approval lifetime | Pending requests and forms are process-local and never survive a restart; clients drop the old prompt and re-fetch pending requests on reconnect | `packages/core/src/session/execution/restart.ts`, `packages/core/src/permission.ts` |
| Turn diffs | `GET /api/session/:id/diff` returns structured `FileDiff.Info[]` for a turn range, comparing recorded snapshots or the working copy | `packages/protocol/src/groups/session.ts`, `packages/schema/src/file-diff.ts`, `packages/core/src/session/diff.ts` |
| Projects, worktrees and locations | `Project` (canonical path, vcs, commands, icon), `Worktree` (git worktree with create/remove/refresh), `Location` = directory + optional workspaceID. `Workspace` is a *different* concept — a provider-backed execution environment with `create/provision/connect/destroy` and **no registered drivers in this repo**, so it cannot back the product's workspace picker | `packages/schema/src/project.ts`, `packages/schema/src/workspace.ts`, `packages/schema/src/worktree.ts`, `packages/core/src/workspace/driver.ts`, `packages/schema/src/location.ts` |
| Orchestration surface | Tasks, workflows (start/pause/resume/retry/cancel/save), channels, mailbox, teams — all already exposed as endpoints | `packages/protocol/src/groups/orchestration.ts`, `packages/core/src/workflow/*`, `docs/workflows.md` |
| Server auth | Optional HTTP Basic (`supercode` / password) or `?auth_token=`; browser Basic challenge suppressed for fetch via `sec-fetch-mode`; CORS allowlist with localhost defaults | `packages/server/src/auth.ts`, `packages/server/src/middleware/authorization.ts`, `packages/server/src/cors.ts` |
| Short-lived credentials | Single-use PTY connect tickets consumed at WebSocket upgrade, skipping the Basic check for ticketed URLs | `packages/schema/src/pty-ticket.ts`, `packages/protocol/src/groups/pty.ts`, `packages/server/src/handlers/pty.ts` |
| WebSocket precedent | Effect `HttpServerRequest.upgrade`, single-writer outbox queue for frame ordering, custom close codes (`4404`), replay-from-`cursor` on attach | `packages/server/src/handlers/pty.ts` |
| Client reconnect precedent | Status `connecting \| connected \| reconnecting`, idle timeout 45s against a 15s keepalive, foreground threshold 20s, bounded event history, oversized-event resync | `packages/client/src/solid/connection.ts`, `packages/client/src/shared-events.ts` |
| Reconnect honesty in UI | The workflow panel already states freshness and connection state instead of rendering a missed connection as worker failure | `docs/workflows.md` |

### Incomplete scaffolding

| Area | What exists | Why it is not usable as-is |
| --- | --- | --- |
| Account tables | `account`, `account_state`, `control_account` with `email`, `url`, `access_token`, `refresh_token`, `active_org_id` | Legacy upstream hosted-console remnants. No runtime consumer outside generated schema and migrations; no password, no tenant scoping, no machine concept. Do not extend — model the remote account separately. |
| Catalog leftovers | `hono`, `tailwindcss`, `@kobalte/core`, `@corvu/drawer`, `shiki`, `marked`, `dompurify`, `@pierre/diffs`, `@openauthjs/openauth`, `@sentry/*`, `@playwright/test` | Declared in the root catalog, imported nowhere. Candidates for reuse (Tailwind, hono) or deletion; do not assume they work. |
| Node deployment target | Conditional `#sqlite`, `#pty`, `#fff` imports give partial Node shims | The Node build target was removed deliberately (`docs/upstream.md`); `Bun.file` is used with no fallback in `packages/core/src/workflow.ts` and `packages/core/src/git.ts`. The control plane must therefore be a Bun service, or must avoid `@supercode/core` entirely. |
| Socket shutdown tracking | A `TODO` in the PTY route notes graceful-shutdown socket tracking is missing | Matters for the redeploy/rollback story; the connector must tolerate abrupt closes, not rely on graceful ones. |

### Absent — new work

- Accounts, tenants, machines, pairing, device credentials, grants.
- Any outbound connection from a machine to anything.
- Machine registry, workspace/session index, anchors at rest, notification registrations.
- A durable pending-approval table. Only saved `always` rules persist (`permission` table); pending requests are in-memory.
- An archive or unarchive operation. `time_archived` exists and `supercode session prune --archived` reads it, but the only writer is session import carrying an archived payload (`packages/core/src/session/transfer.ts`) — there is no user-facing archive action to surface.
- A TLS listener on the local server. `packages/server/src/process.ts` uses plain `createServer()` and `ServerOptions` has no certificate fields; TLS is the reverse proxy's job.
- Web app, mobile app, any DOM-rendered UI. `dev:vite` is Vite running the **terminal** TUI through a Bun/native module runner (`packages/cli/dev/tui.ts`, environment `native`, consumer `server`) — there is no `index.html` anywhere under `packages/`.
- React, React Native, Expo, or any mobile tooling.
- Dockerfile, compose file, systemd/launchd unit, or hosting documentation. Docker was removed upstream (`docs/upstream.md`).
- Rate limiting, JWT/session tokens, refresh tokens for clients, device pairing, mTLS, keychain integration, at-rest encryption helpers.
- Server-side search, notification fan-out, audit logging.
- Per-route authorization. Any authenticated client can address any location and any session; the single shared password is the whole model.

### Multi-client today

Multiple clients can attach to one server concurrently — the TUI's own tabs do it, and the README states several TUIs can attach to the same sessions. There is no presence, ownership or arbitration concept. Two clients can send prompts to the same session; core serializes them through `session_inbox` with durable admission and idempotent IDs, so the second prompt is admitted and delivered at the next safe boundary rather than rejected. Two clients answering the same approval is untested and currently decided by whichever `reply` reaches `Permission.reply` first (`packages/core/src/permission.ts`), with no conflict surfaced. The remote layer must add presence and a loser-is-told outcome; it does not need to invent prompt serialization.

Three further facts bound what a remote UI can honestly show. There is no `status`/`busy` field on a session: busy is process-local (`SessionExecution.active`) plus a durable execution claim, and the closest API view is `session.active`, documented as drains "currently owned by this Supercode process". `time_archived` exists but no current code writes it, so there is no archive or unarchive operation to surface. And the execution claim is a restart-recovery marker, not clustered ownership — so a remote client must never treat "not in `session.active`" as "not running".

### Audit corrections that shaped the design

- **Approvals are opt-in in this fork.** `ask` can only come from a plugin `permission.evaluate` hook (`packages/core/src/permission.ts`, `docs/upstream.md`). Any acceptance test that demonstrates remote approvals must configure such a hook; a stock deployment will never raise one.
- **Pending approvals are in-memory.** They do not survive a restart, and clients are expected to re-fetch on reconnect (`packages/core/src/session/execution/restart.ts`). "Stale approval" therefore means "answered while the machine was restarting", not "answered a week later".
- **Event payloads are not retained by default.** Replay must be built on the message projection (D4), not on `session.log`.
- **There is no TLS listener and no per-session authorization.** The server uses plain `node:http` with a single shared password, and any authenticated client can address any location and any session. This is acceptable for a loopback-bound single-user server and is the reason the control plane must never proxy the local API wholesale (D2).

---

## Context & Research

### External references

- **Claude Code Remote Control** (`https://code.claude.com/docs/en/remote-control`, changelog through v2.1.296, Oct 2026). It is the closest interaction reference and it is explicitly a **relay, not a remote runtime**: the machine dials outbound, registers, polls, and streams; Anthropic's API routes messages; execution and files stay local. Notably it **does store the session transcript on Anthropic servers while connected** ("the session transcript, including your messages, Claude's responses, and tool activity, is stored on Anthropic servers… retained under the Data usage policy"), and it is unavailable under Zero Data Retention or HIPAA configurations. Its multi-machine story is thin: sessions appear in one flat list, distinguished by a hostname-derived title and a computer icon; there is no machine registry or machine management UI. Approval prompts and `AskUserQuestion` are forwarded and stay open until answered; other dialogs expire after five minutes by default. Push is content-decided by the product, not the user, and sessions survive laptop sleep by reconnect.
- **Expo SDK 57** is the current stable (RN 0.86; SDK 58 is in beta on RN 0.88 RC). `expo/fetch` is installed as the global `fetch` on Android and iOS in SDK 57 and supports streaming response bodies, so SSE can be consumed without a third-party library; WebSocket is a core RN API. `react-native-sse` exists but has had no release since 2024-03.
- **Mobile lifecycle is a hard constraint, not a tuning problem.** iOS suspends background apps; Android Doze suspends network access and steers persistent connections to FCM. Background sockets are not a strategy: close on background, reconnect on foreground, deliver while-backgrounded events by push.
- **`expo-secure-store`** is Keychain (iOS) / Keystore-backed `SharedPreferences` (Android); Expo warns about historical ~2 KB value limits, so tokens only. It has no web equivalent, and it does not survive an Android uninstall.
- **RFC 8252** requires native apps to use an external user-agent for OAuth and to implement PKCE. Expo's `expo-auth-session` / `expo-web-browser` implement this with `ASWebAuthenticationSession` and Chrome Custom Tabs. Embedded webviews are explicitly discouraged.
- **TanStack Query v5** works in both React DOM and React Native, with documented `focusManager` (AppState) and `onlineManager` (NetInfo) wiring — the standard way to reconcile after a suspension instead of trusting missed events.
- **Coolify**: see the deployment section; specifics verified against current Coolify documentation and marked where a spike is required.

---

## Key Technical Decisions

**D1. The control plane is a new Bun service in `packages/control`; the machine link is a separate process, not a server mode.**
The local server is a single-user, filesystem-authoritative process whose API the README already describes as shell-equivalent. Making it dial outbound would put cloud connectivity inside the process that owns the tools, force every ad-hoc TUI-started server to carry a connector, and make revocation harder to reason about. The connector instead runs as `supercode remote` — a client of the local server over loopback using the same registration file the TUI uses, exactly as `--server <URL>` already allows (`packages/cli/src/commands/commands.ts`). Dependency direction is preserved: the connector depends on `@supercode/client`, never on core or server.

**D2. The remote wire contract is new and narrow, not a proxy of the local API.**
Exposing the local `HttpApi` to the internet is unacceptable: `fs.write`, `credential.*`, `pty.connect`, `debug.*`, `shell.*` and `mcp.*` are all reachable through it. The control plane therefore implements an explicit method allowlist — a small set of session-scoped operations — and relays only those. Everything else is rejected at the control plane, not at the machine. This is the primary path-traversal and privilege-escalation control.

**D3. One framed protocol, two namespaces, over WebSocket on both hops.**
Machine → control plane and client → control plane both use one envelope (`hello`, `welcome`, `req`, `res`, `evt`, `snapshot`, `sub`, `resync_required`, `ping`, `pong`, `revoked`). HTTP is used for cold reads and login; the socket carries the live stream and relayed requests. WebSocket over SSE because the client hop is genuinely bidirectional, because RN's `EventSource` support is absent from core and its library ecosystem is stale, and because the repository already has a working Effect WebSocket server pattern in the PTY route (`packages/server/src/handlers/pty.ts`) including ordered single-writer output and custom close codes.

**D4. Replay is served from the machine's projected message history plus a state refetch; two distinct counters do two distinct jobs.**
The obvious mechanism — replay the durable event log from a cursor — is available but **not usable by default**: `Bus.configured({persist})` gates the raw payload rows and the CLI-managed server never enables it (`packages/core/src/bus.ts`, `packages/cli/src/server-process.ts`), so `session.log?after=` returns only a `log.synced` watermark in a stock deployment. The plan therefore replays from what is always durable: the `session_message` projection, which carries a per-session `seq` with a unique `(session_id, seq)` index and is already exposed as a cursor-paginated read (`packages/core/src/session/sql.ts`, `packages/core/src/session/store.ts`, `packages/protocol/src/groups/message.ts`).

The two counters are not interchangeable and must not be compared: `Event.Seq` is per-aggregate and is what live stream frames carry, so it is the **gap detector** for the live socket; `session_message.seq` is the per-session transcript order, so it is the **transcript authority**. A reconnect fetches messages forward from the client's last message anchor and refetches the volatile state the projection does not carry: active executions (`session.active`), pending inbox items (`session.inbox.list`), and pending approvals (`session.permission.list`). Enabling `events.persist` for event-level replay is an option, not a dependency, and is recorded with its storage cost in the open questions. An anchor the machine cannot serve yields `resync_required`, never a silent gap.

**D5. Local execution stays authoritative; remote clients narrow permission, never widen it.**
A remote client can answer a pending request and nothing else. It cannot create `always` grants beyond what the local ruleset permits, cannot edit the ruleset, and cannot invoke any tool directly. Approval answers travel to the machine and are applied by `Permission.reply` (`packages/core/src/permission.ts`) under the same `deny`-wins evaluation. The connector performs no policy evaluation of its own.

**D6. Trusted relay for the first release, with an encrypted mode reserved in the envelope.**
The control plane can read content in transit and does not persist it. This is a deliberate, stated tradeoff, not a hidden one: "files remain local" is not the same claim as "content never leaves the machine", and the README-level wording must say so. The alternative — end-to-end encryption — is costed in "Alternative Approaches Considered" and deferred because browser key management, multi-device recovery, server-side search and content-free notifications are each a product in themselves. The envelope carries `key_id` and `enc` fields from the first frame so the mode is additive rather than a protocol break.

**D7. Machines authenticate by proof of possession of an Ed25519 key, established through a device-code pairing ceremony.**
The machine generates its keypair locally; only the public key is registered. Every connection signs a server nonce. Revocation is deleting a key server-side and takes effect on the next frame, and rotation is a new key on the same machine record. This is the same shape as the existing short-lived PTY ticket idea (`packages/schema/src/pty-ticket.ts`) generalized to a durable identity.

**D8. Prompt idempotency reuses the core's inbox-item semantics instead of inventing a second mechanism.**
`session.prompt` already accepts a caller-supplied message ID and is idempotent when the session and type match, whether the item is pending or already delivered (`AGENTS.md`, V2 Session Core; `packages/schema/src/session-inbox.ts`). The client's message ID is the idempotency key for prompts. Every other relayed command carries a separate idempotency key recorded in a bounded connector-side dedupe table.

**D9. One universal Expo app for web and native, with a shared layer that has no Expo or DOM dependency.**
`packages/remote-ui` holds screens and components built only from React Native primitives; `packages/remote-client` holds the typed client, transport and query layer in pure TypeScript; the Expo app composes them. The escape hatch is explicit and cheap: if the web experience outgrows Expo's web output, a Vite shell replaces only the outermost layer. The rejected alternative — two UIs from the start — is costed below.

**D10. The control plane is deployed on Coolify as a single-host Compose application with Postgres; the connector is not containerized for users.**
Coolify hosts the control plane, the web build and Postgres. Machines run the connector the way they already install Supercode (`install.sh`, Bun). This keeps the deployment surface to one host and one database, whose availability limits are stated rather than hidden.

---

## Alternative Approaches Considered

| Approach | Why not chosen |
| --- | --- |
| **Extend the local server with an outbound "remote" mode** | Puts cloud connectivity inside the process that owns the filesystem and tools; forces every server instance to carry it; makes revocation and credential rotation a server concern; and the connector could not be upgraded without restarting sessions. Rejected in favour of a sidecar client (D1). |
| **Proxy the full local `HttpApi` through the control plane** | The local API is shell-equivalent by the project's own security note. A generic proxy would expose `fs.write`, `pty.connect`, `credential.*` and `debug.*` to any authenticated account. Rejected in favour of an explicit allowlist (D2). |
| **Store a control-plane event buffer so offline clients can read history** | Makes the control plane the store of record for content, which contradicts the local-authority boundary and turns a control-plane compromise into a content compromise. Rejected in favour of machine-side replay (D4), accepting that an offline machine means no new content. |
| **End-to-end encryption from day one** | See the dedicated comparison below. Deferred, not dismissed. |
| **Two separate UIs (Solid/Vite web + React Native mobile) sharing only types** | Highest per-platform quality and no react-native-web compromises, but doubles the UI surface for a first release that must ship both apps at once. The chosen design keeps this outcome reachable later without a rewrite. |
| **A responsive PWA instead of a native mobile app** | Explicitly excluded by the brief. Also cannot deliver the required push behaviour on iOS. |
| **Polling the machine instead of a persistent socket** | Loses ordered live activity and adds latency to approvals; the machine already has a durable message history, so a socket plus anchor replay is strictly better. |
| **Exposing the local server over a tunnel (Tailscale, Cloudflare Tunnel, ngrok)** | Solves transport but not identity, tenancy, pairing, mobile UX or notifications, and still exposes a shell-equivalent API to the client. Useful as an operator escape hatch, not as the product. |

### Trusted relay vs end-to-end encryption

| Consequence | Trusted relay (chosen) | End-to-end encrypted |
| --- | --- | --- |
| What the control plane can read | All content in transit: prompts, model output, tool output, diffs, file paths | Routing metadata only: machine, session, timestamps, sizes |
| Browser clients | Simple: cookie session, no key material in the page | Hard: the page needs a key; a cookie cannot carry it, so a per-device key must be provisioned and re-provisioned on every new browser |
| Multi-device and recovery | Any device that logs in works | Every device must be enrolled; losing the last device loses history unless a recovery key exists, which weakens the model |
| Server-side search | Possible later, but deliberately not built (D6) | Impossible server-side; search must be per-device over fetched content |
| Notifications | Can carry content; the product chooses not to | Structurally content-free — only "something happened" |
| Compromised control plane | Content of connected sessions is exposed | Only metadata; content stays opaque |
| Compromised relay at rest | Nothing to steal if content is never persisted | Nothing to steal |
| Effort | Baseline | +3 to 5 engineer-weeks plus an ongoing key-management surface, and a worse first-run experience |

The chosen position is the middle: **content in transit, never at rest, metadata always.** It is stated plainly in the product's own docs and in the pairing flow, not buried. A per-machine `metadata_only` switch that refuses to relay content is included as a cheap safety valve (U17) and is the honest answer for a user who wants the E2EE property today.

---

## High-Level Technical Design

> *This illustrates the intended approach and is directional guidance for review, not implementation specification. The implementing agent should treat it as context, not code to reproduce.*

### Component boundaries

```mermaid
flowchart TB
  subgraph machine["User machine (unchanged authority)"]
    TUI["TUI / CLI"]
    SRV["Supercode server<br/>packages/server + packages/core<br/>SQLite · sessions · tools · permissions"]
    CONN["Connector<br/>supercode remote<br/>packages/remote"]
    TUI --> SRV
    CONN -->|"loopback typed HTTP + SSE<br/>@supercode/client"| SRV
  end

  subgraph coolify["Coolify host"]
    CP["Control plane<br/>packages/control<br/>accounts · registry · relay · notifications"]
    PG[("Postgres<br/>accounts · machines · index · anchors · audit")]
    WEB["Web build<br/>universal app export"]
    CP --> PG
  end

  CONN ==>|"outbound WSS<br/>machine socket"| CP
  CP ==>|"WSS<br/>client socket"| WEB
  CP ==>|"WSS<br/>client socket"| MOB["Mobile app<br/>iOS · Android"]
  CP --> PUSH["Push provider<br/>Expo Push"]
  PUSH -.->|"content-free payload"| MOB
```

### Pairing sequence

```mermaid
sequenceDiagram
  participant U as User (web or mobile)
  participant CP as Control plane
  participant C as Connector on machine

  C->>C: generate Ed25519 keypair
  C->>CP: POST /pairing/start (public key, machine name hint)
  CP-->>C: device_code, user_code, expires_in
  C->>U: print "open https://… and enter K7QP-2M4X"
  U->>CP: sign in, enter user_code
  CP-->>U: show machine name, fingerprint, requested scopes
  U->>CP: approve
  CP-->>C: enrollment (machine_id, server public key, generation)
  C->>CP: POST /machine/challenge
  CP-->>C: nonce (single-use, short TTL)
  C->>CP: WSS /machine — hello + signature over the nonce
  CP-->>C: welcome (heartbeat interval, protocol version)
  C->>CP: snapshot (workspaces, sessions)
  CP-->>U: machine online
```

### Prompt, approval and reconnect

```mermaid
sequenceDiagram
  participant A as Client A (web)
  participant B as Client B (mobile)
  participant CP as Control plane
  participant C as Connector
  participant S as Supercode server

  A->>CP: req session.prompt (id = message id)
  CP->>C: req session.prompt (id = message id)
  C->>S: POST /api/session/:id/prompt
  S-->>C: admitted (inbox item)
  C-->>CP: res ok
  CP-->>A: res ok
  S-->>C: evt stream (tool call)
  C-->>CP: evt seq 41
  CP-->>A: evt seq 41
  CP-->>B: evt seq 41
  S-->>C: permission.asked
  C-->>CP: evt (approval pending)
  CP-->>B: push "approval needed" (no content)
  B->>CP: req session.permission.reply (once)
  CP->>C: req session.permission.reply (once)
  C->>S: POST /api/permission/.../reply
  C-->>CP: res ok
  CP-->>B: res ok
  CP-->>A: evt approval resolved
  Note over A,C: Client A loses network. Local execution continues.
  A->>CP: reconnect, anchor {session: msg_…}
  CP->>C: req session.messages after msg_…
  C->>S: GET /api/session/:id/message?cursor=…
  S-->>C: messages after the anchor, plus active/inbox/approval state
  C-->>CP: res (forward window)
  CP-->>A: res (forward window)
  Note over A,B: Both clients converge on the same transcript.
```

### Session state as the clients must show it

| Machine | Connection | Session | What the client shows |
| --- | --- | --- | --- |
| online | connected | running | live transcript, stop control |
| online | connected | waiting for approval | approval card, countdown-free, actionable |
| online | connected | idle | last turn, prompt box, "completed" or "failed" from `outcome` |
| online | reconnecting | any | "reconnecting", last known state, actions disabled |
| offline | — | last known | index entry with `last seen`, content unavailable, explicit reason |
| revoked | — | any | "machine unpaired", no retry, local sessions unaffected |

---

## Data Ownership, Schemas and Protocol

### Ownership

| Record | Owner | Notes |
| --- | --- | --- |
| Session, message, tool output, diff, snapshot, pending approval | **Machine** (local SQLite) | Unchanged. The remote layer never becomes the store of record. |
| Event ordering | **Machine** (`Event.Seq` per session aggregate for live stream gaps; `session_message.seq` for transcript order) | Clients hold replay anchors; the control plane stores them but does not author them. |
| Provider credentials, workspace paths, local permission rules | **Machine** | Never transmitted. The control plane knows a workspace's display name and path only if the user's index snapshot includes it. |
| Account, password hash, login sessions, refresh tokens | Control plane (Postgres) | |
| Machine identity: public key, name, generation, revocation | Control plane | Private key never leaves the machine. |
| Pairing codes, grants, push registrations | Control plane | |
| Workspace and session **index** (display name, path, title, status, last activity) | Control plane, explicitly a cache | Rebuilt from the machine on every reconnect; a `revision` mismatch forces a rebuild. |
| Client replay anchors | Client (authoritative) and control plane (convenience) | An anchor is the last `SessionMessage.ID` the client holds, resolved server-side to a per-session `seq`. A cold client that lost local storage can recover from the control-plane copy. |
| Audit records | Control plane | Actor, action, target, result, timestamp. Never payloads. |

### Control-plane schema (Postgres, snake_case)

```text
account(id, email unique, password_hash, created_at, disabled_at)
login_session(id, account_id, device_label, platform, refresh_token_hash,
              created_at, last_used_at, expires_at, revoked_at)
machine(id, account_id, name, hostname, os, arch, supercode_version,
        generation, status, last_seen_at, created_at, revoked_at)
machine_key(id, machine_id, public_key, algorithm, created_at, revoked_at, last_used_at)
pairing_request(id, device_code_hash unique, user_code unique, public_key,
                machine_name_hint, expires_at, status, approved_by, approved_at, consumed_at)
grant(id, account_id, machine_id, scope, created_at, revoked_at)      -- MVP: one implicit owner grant
workspace_index(machine_id, workspace_id, project_id, canonical_path, name, kind,
                vcs, revision, last_seen_at)
session_index(machine_id, session_id, workspace_id, parent_id, title, outcome,
              status, last_activity_at, revision)
approval_index(machine_id, session_id, request_id, action, resource_summary,
               created_at, resolved_at)                                -- metadata only
anchor(login_session_id, machine_id, session_id, after_message_id, updated_at)
push_registration(id, account_id, platform, token unique, device_label,
                  created_at, last_seen_at, disabled_at)
audit_event(id, account_id, machine_id, actor, action, target, result, created_at)
```

Tenant isolation is structural: every machine-scoped table carries `machine_id` and every query is scoped by the account that owns it, with a composite index on `(account_id, …)` where the table carries `account_id` directly. The isolation test in U17 asserts that a query for another account's machine returns not-found rather than forbidden, so existence is not leaked.

### Connector-local schema (SQLite, connector-owned file)

```text
command_log(idem_key primary key, method, session_id, status, result_json, created_at)
  -- status: pending | done | unknown ; pruned past a retention window
outbox(id, machine_id, frame_json, created_at)
  -- bounded local buffer of events produced while the control plane was unreachable
```

### Protocol frames (directional guidance)

```jsonc
// machine → control plane
{ "t": "hello", "v": 1, "machine_id": "mch_…", "key_id": "key_…",
  "nonce_id": "non_…", "sig": "…", "resume": { "after": 0 } }
{ "t": "snapshot", "kind": "workspaces", "revision": 12, "data": [ … ] }
{ "t": "snapshot", "kind": "sessions",  "revision": 41, "data": [ … ] }
{ "t": "res", "id": "req_…", "ok": true, "data": { … } }
{ "t": "res", "id": "req_…", "ok": false, "error": { "code": "already_resolved" } }
{ "t": "evt", "session_id": "sc_…", "event_seq": 42, "event": { … } }
{ "t": "evt", "session_id": "sc_…", "ephemeral": true, "event": { … } }
{ "t": "pong" }

// client → control plane
{ "t": "hello", "v": 1, "anchors": { "mch_…/sc_…": "msg_…" } }
{ "t": "req", "id": "req_…", "machine_id": "mch_…", "method": "session.prompt",
  "params": { … }, "idem": "sc_msg_…" }
{ "t": "sub", "machine_id": "mch_…", "session_id": "sc_…", "after_message": "msg_…" }
{ "t": "ping" }

// either direction
{ "t": "resync_required", "machine_id": "mch_…", "session_id": "sc_…", "reason": "anchor_unavailable" }
{ "t": "revoked", "reason": "machine_unpaired" }
```

Relayed methods (the allowlist) in the first release, named by their real endpoint IDs:

`session.list`, `session.get`, `session.create`, `session.prompt`, `session.active`, `session.messages`, `session.interrupt`, `session.diff`, `session.inbox.list`, `session.inbox.cancel`, `session.permission.list`, `session.permission.reply` (payload field `decision`), `project.list`, `location.get`, `worktree.list`, `task.list`, `workflow.list`.

Nothing else is reachable — notably not `fs.*`, `credential.*`, `pty.*`, `shell.*`, `debug.*`, `mcp.*`, `provider.*`, `config.*` or the `session.form.*` family (forms are a separate interactive channel with no remote surface in the MVP). Every name above is a real `HttpApiEndpoint` ID and must be re-verified by grep before U4 and U5 land; a wrong ID here is a silent hole in the allowlist.

---

## Threat Model and Security Decisions

| Threat | Control |
| --- | --- |
| **Path traversal / privilege escalation through a relayed call** | Method allowlist at the control plane (D2). The machine rejects unknown methods too — defence in depth, not a single check. No relayed method takes a filesystem path as a free-form parameter; workspace selection uses an opaque ID resolved by the machine. |
| **Cross-account access to a machine or session** | Every relayed request is authorized against `(account_id → grant → machine_id)` before it is forwarded. Not-found is returned for another account's machine so existence is not leaked. Tested in U17. |
| **Compromised client credential** | Short-lived access tokens (≈15 min) plus rotating refresh tokens bound to a `login_session` row. A device can be revoked individually; revoking a machine credential and revoking a client credential are separate operations with separate audit records. |
| **Compromised control plane** | Content is not at rest (D6), so exposure is limited to live traffic and metadata. Logs are structured with an explicit field allowlist; payload fields are never logged. The `metadata_only` per-machine switch refuses content relay entirely. |
| **Compromised relay in transit** | TLS everywhere; the machine verifies the control plane's certificate normally. Content is not end-to-end encrypted in this release — stated, not implied. |
| **Secret leakage in logs, errors or notifications** | Relay errors carry a code and a static message; provider names, file contents and prompts never enter an error string. Push payloads carry `{machine, session, kind}` only. The audit table has no free-text payload column. |
| **Stolen machine key** | Proof-of-possession per connection with a server nonce, so a stolen public key is useless; a stolen private key is bounded by revocation, which terminates the socket mid-stream and invalidates every client stream for that machine. Key generation, rotation and revocation are all first-class operations. |
| **Approval escalation from a remote client** | Remote clients answer pending requests only. They cannot edit the ruleset, cannot create `always` grants that the local ruleset would not have offered, and cannot call tools directly. `deny` still wins locally. |
| **Replay or duplicate command execution** | Idempotency keys with a recorded outcome (D8); uncertain outcomes surfaced as `unknown` with a read-back reconciliation path rather than a blind retry. |
| **Approval answered twice, or by a stale client** | The machine is the arbiter. The first `reply` wins; a second returns `already_resolved`. On reconnect the control plane re-reads `permission.request.list` and reconciles its index rather than trusting it. |
| **Denial of service against the control plane** | Per-account and per-machine rate limits on pairing attempts, login attempts, socket connections and relayed requests; bounded per-client outbound queues with overflow producing `resync_required` instead of unbounded memory growth. |
| **Malicious machine (a paired machine is hostile)** | The control plane treats machine-supplied index data as untrusted input: display strings are length-bounded and sanitized before storage and rendering; the index is never used for authorization. |
| **Local policy bypass by the connector** | The connector holds no policy logic. It is a client; every action it relays lands on the same endpoints the TUI uses, subject to the same evaluation. |

---

## Remote UX

### Screens

1. **Sign in** — email/password; error states for wrong credentials, revoked device, disabled account.
2. **Machines** — cards per paired machine: name, hostname, platform, Supercode version, online/offline with last-seen, running-session count, unpaired state, "Pair a machine" affordance with the pairing-code entry.
3. **Workspaces** — the locations available on the selected machine, grouped by project: each project with its root directory, its git worktrees and any additional session directories, showing path, VCS and last activity. A location is addressed by an opaque id the machine resolves; the client never sends a path. Empty state explains how to add a project on the machine.
4. **Sessions** — per workspace: title, status, outcome, last activity, unread marker; "New session" action.
5. **Live session** — transcript (user, assistant, tool calls with collapsible output), a live status row, subagent and workflow rows, an input box, and a stop control. On wide screens a right pane holds activity and approvals; on mobile these are tabs.
6. **Diff review** — per-file list for the current turn range with add/remove counts, then a unified or split patch view; mobile defaults to unified.
7. **Approvals inbox** — cross-machine, cross-session list of pending requests with the action, affected resources and one-tap answer. This is where an *approval* notification lands.
8. **Machine detail** — pairing info, key fingerprint, last connection, revocation, `metadata_only` toggle, audit trail for the account.

### States that must be distinguishable

`offline` (machine unreachable — content unavailable, reason given), `reconnecting` (socket down, retrying, actions disabled, last-known state labelled as such), `stale` (connected but a cursor gap is being resynced), `waiting for approval` (actionable, never auto-dismissed), `running`, `idle`, `succeeded`, `failed`, `interrupted` (the last three are the full `Session.Info.outcome` vocabulary), `unpaired`, `revoked`, `no workspace access`.

The repository already has the vocabulary for this and should be followed rather than reinvented: the workflow panel "states freshness, not implied" and never renders "a missed connection as worker failure" (`docs/workflows.md`). The same rule applies here: a dropped socket is a connection state, never a session failure.

### Why web first, and why mobile is not a PWA

The brief requires an installable mobile app. iOS cannot deliver the required background notification behaviour to a PWA reliably, and the product needs Keychain/Keystore-backed credentials rather than browser storage. The web app remains the primary surface for diff review and long transcripts, which is why the desktop layout gets a two-pane treatment and the shared layer must not assume a phone viewport.

---

## Implementation Units

> Nineteen units across five phases. The count is deliberately above the usual range for a single plan: the program spans three deployables (control plane, connector, app) plus a deployment surface, and each unit below is a distinct landing. Units are ordered by dependency; U-IDs are stable across edits.

```mermaid
flowchart TB
  U1["U1 control skeleton"] --> U2["U2 accounts"]
  U2 --> U3["U3 pairing + machine identity"]
  U3 --> U4["U4 connector"]
  U4 --> U5["U5 relay + registry"]
  U5 --> U6["U6 shared app foundation"]
  U6 --> U7["U7 web app"]
  U6 --> U8["U8 mobile app"]
  U7 --> U8
  U7 --> U9["U9 session start + live transcript"]
  U8 --> U9
  U9 --> U10["U10 live activity"]
  U9 --> U12["U12 approvals"]
  U9 --> U13["U13 diff review"]
  U9 --> U14["U14 multi-client presence"]
  U12 --> U14
  U10 --> U11["U11 stop + inbox"]
  U5 --> U15["U15 replay + resync"]
  U15 --> U17["U17 security hardening"]
  U5 --> U17
  U12 --> U16["U16 push notifications"]
  U14 --> U16
  U15 --> U18["U18 Coolify deployment"]
  U16 --> U18
  U17 --> U18
  U18 --> U19["U19 cross-machine acceptance"]
```

### Phase A — Control plane and machine link

### U1. Control-plane service skeleton

**Goal:** A deployable Bun service in `packages/control` with configuration, Postgres connectivity, migrations, and health/readiness endpoints, implementing a typed `HttpApi` named `"remote"`.

**Requirements:** R12, R13, R19, R20, R22

**Dependencies:** None

**Files:**
- Create: `packages/control/package.json`, `packages/control/src/index.ts`, `packages/control/src/process.ts`, `packages/control/src/config.ts`, `packages/control/src/db/*`, `packages/control/src/migrations/*`
- Create: `packages/schema/src/remote/*` (shared remote domain schemas)
- Create: `packages/protocol/src/remote/*` (the `"remote"` `HttpApi`, including the session, machine, relay and pairing groups that U3–U5 and U9 implement — the full contract lands here so Phase A can be built and tested against it)
- Modify: `packages/client/script/build.ts`, `packages/client/package.json` (generate and export `./remote`)
- Test: `packages/control/test/health.test.ts`, `packages/control/test/migrations.test.ts`

**Approach:**
- Mirror the existing server's readiness shape rather than inventing one: a `starting → ready → stopping → failed` state machine (`packages/server/src/service-status.ts`) with `GET /healthz` (process liveness, no dependencies) and `GET /readyz` (Postgres reachable, migrations applied).
- The service must not import `@supercode/core` or `@supercode/server`. The reason is trust domain and coupling, not runtime: the control plane is multi-tenant and must not be able to reach the local agent runtime, the credential store, or the filesystem tools, and a shared dependency would make that a matter of discipline rather than structure. Only `@supercode/schema` and `@supercode/protocol` are shared. Enforce it with an import-boundary test in the same style as `packages/cli/test/import-boundaries.test.ts`.
- Migrations are plain SQL applied by a runner with an advisory lock so concurrent container starts cannot race; each migration records its id and checksum.
- Config comes from environment only (no config file): `DATABASE_URL`, `PUBLIC_BASE_URL`, `SESSION_SECRET`, `LOG_LEVEL`, `PAIRING_TTL_SECONDS`, `PUSH_PROVIDER`, plus a documented `.env.example` with no credentials.
- The remote `HttpApi` is the contract both the apps and the connector compile against, generated by the existing codegen so the browser-clean guarantee is inherited (`packages/client/test/import-boundaries.test.ts`).

**Patterns to follow:**
- `packages/server/src/process.ts` (listen/bind/readiness/dispatch), `packages/server/src/service-status.ts`, `packages/protocol/src/api.ts` (group composition and OpenAPI annotations).

**Test scenarios:**
- Happy path: service starts with a valid `DATABASE_URL`, `/readyz` returns ready after migrations, `/healthz` returns 200 before the database is reachable.
- Edge case: migrations run twice concurrently and the second waits rather than failing.
- Error path: an unapplied migration leaves `/readyz` not-ready while `/healthz` stays 200.
- Integration: the generated remote client compiles and bundles with `--target=browser` with no Node or Bun built-ins.

**Verification:** `bun typecheck` passes in the new package; `bun run generate` from `packages/client` produces no unexpected diff; `bun run check` at the root is green.

---

### U2. Accounts, login sessions and credential rotation

**Goal:** Email/password accounts with short-lived access tokens, rotating refresh tokens, per-device login sessions, and revocation.

**Requirements:** R1, R9, R13, R17

**Dependencies:** U1

**Files:**
- Create: `packages/control/src/account/*`, `packages/control/src/auth/*`
- Create: `packages/protocol/src/remote/groups/account.ts`
- Test: `packages/control/test/account.test.ts`, `packages/control/test/auth-rotation.test.ts`

**Approach:**
- Passwords hashed with `Bun.password` (argon2id) — no new dependency.
- Web uses an httpOnly, `Secure`, `SameSite=Lax` cookie; mobile uses `Authorization: Bearer` with a short-lived access token. Both are backed by the same `login_session` row so revocation is one operation.
- Refresh rotation with reuse detection: presenting a consumed refresh token revokes the whole `login_session` and writes an audit record. This is the standard mitigation for token theft and costs almost nothing to build in now.
- Do not extend the legacy `account` tables in `packages/core/src/account/sql.ts`; they are upstream hosted-console remnants with no runtime consumer. The remote account is a new table in a different database.
- Rate-limit login attempts per email and per IP with a bounded counter table.

**Patterns to follow:**
- `packages/server/src/auth.ts` and `packages/server/src/middleware/authorization.ts` for credential decoding and challenge suppression; `packages/protocol/src/errors.ts` for tagged error shapes.

**Test scenarios:**
- Happy path: register, log in, receive access + refresh, refresh, access a protected endpoint.
- Edge case: refresh token reused after rotation revokes the session and the next refresh fails.
- Edge case: two concurrent refreshes with the same token — exactly one succeeds.
- Error path: expired access token returns unauthorized; revoked `login_session` fails both web cookie and mobile bearer.
- Error path: login rate limit trips after N failures within the window and resets after it.
- Integration: a revoked `login_session` fails HTTP and socket authentication with a stable code. Closing an already-open socket on revocation is U17's scenario, because it needs the client socket from U5.

**Verification:** Account isolation holds: two accounts cannot see each other's login sessions or audit records.

---

### U3. Machine pairing, identity and socket authentication

**Goal:** The device-code pairing ceremony, Ed25519 machine identity, authenticated machine socket, heartbeat, and revocation.

**Requirements:** R1, R13, R17

**Dependencies:** U2

**Files:**
- Create: `packages/control/src/pairing/*`, `packages/control/src/machine/*`, `packages/control/src/socket/machine.ts`
- Create: `packages/protocol/src/remote/groups/pairing.ts`, `packages/protocol/src/remote/groups/machine.ts`
- Test: `packages/control/test/pairing.test.ts`, `packages/control/test/machine-auth.test.ts`, `packages/control/test/revocation.test.ts`

**Approach:**
- Ceremony: `POST /pairing/start` returns a device code, a human code (Crockford-style base32, hyphenated, unambiguous alphabet) and a TTL; the human code is looked up by the approving user and is single-use. Only the hash of the device code is stored.
- The machine generates an Ed25519 keypair locally and sends only the public key. Pairing completes with an enrollment response carrying `machine_id`, the server's public key and a generation counter.
- Every socket connection is authenticated by a signature over a **server-issued single-use nonce**, obtained from `POST /machine/challenge` immediately before the upgrade. The nonce is short-lived and consumed on use, so a captured frame cannot be replayed and the socket itself never carries a reusable bearer credential. The `hello` frame references the nonce by id and carries the signature; a `hello` whose nonce is unknown, expired or already consumed is rejected before any other frame is processed.
- Heartbeat interval is server-specified in `welcome`; the machine sends `ping` and expects `pong`. Missed heartbeats move the machine to `offline` in the registry without revoking anything.
- Revocation deletes the key, closes the socket with a distinguishable close code, emits `revoked` to every subscribed client, and clears index rows for that machine. Rotation registers a new key on the same machine record, so client anchors and index history survive.
- Use the existing Effect WebSocket pattern: `HttpServerRequest.upgrade`, a single-writer outbox queue for frame ordering, and custom close codes (`packages/server/src/handlers/pty.ts`).

**Patterns to follow:**
- `packages/server/src/handlers/pty.ts` (upgrade, ordered writer, close codes), `packages/schema/src/pty-ticket.ts` (short-lived credential shape), `packages/cli/src/services/service-registration.ts` (0600 file handling for the machine's own key file).

**Test scenarios:**
- Happy path: start pairing, approve as a signed-in user, complete enrollment, connect with a valid signature, receive `welcome`.
- Edge case: an expired pairing request cannot be approved; a consumed device code cannot be reused.
- Edge case: the same user code is guessed by another account — approval is rejected because the code is bound to the requesting device code, not the account.
- Error path: a signature over the wrong nonce, a signature from a different key, and a replayed nonce each fail with distinct codes.
- Error path: a revoked key's next connection is refused, and an established socket is closed on revocation.
- Integration: revocation closes the machine socket and every subscribed client socket for that machine, and the machine's index rows disappear.

**Verification:** A second account cannot approve, complete or observe another account's pairing request.

---

### U4. Machine connector

**Goal:** `supercode remote` — an outbound connector process that attaches to the local server, runs the machine half of the pairing ceremony, publishes a snapshot, relays allowlisted requests, maintains replay anchors and dedupes commands.

**Requirements:** R1, R3, R8, R14, R18, R19

**Dependencies:** U3

**Files:**
- Create: `packages/remote/package.json`, `packages/remote/src/*`
- Modify: `packages/cli/src/commands/commands.ts` (add the `remote` command group), `packages/cli/src/index.ts`
- Test: `packages/remote/test/relay.test.ts`, `packages/remote/test/dedupe.test.ts`, `packages/remote/test/outbox.test.ts`

**Approach:**
- The connector owns the **machine half of pairing**, which U3 does not cover: generating the Ed25519 keypair, calling `POST /pairing/start`, displaying the human code with the URL to approve it at, waiting for approval, storing the enrollment (machine id, server public key, generation) alongside the private key in a 0600 file, and requesting a nonce before every connect. `supercode remote pair` is a first-class command, not an implicit side effect of starting the link.
- The connector is a client of the local server using `@supercode/client` exactly as the TUI does, resolving the service registration file or accepting `--server <URL>` (`packages/cli/src/commands/commands.ts` already exposes that flag). It never imports core or server.
- Live activity comes from `GET /api/event` (one stream, all locations). Replay comes from the machine's message projection: `GET /api/session/:id/message` paginated forward from the client's last anchor, plus a state refetch of `session.active`, `session.inbox.list` and `permission.request.list` for the volatile state the projection does not carry. `session.log` is **not** used for history — event payload persistence is off by default (D4).
- The local server's API is explicitly volatile (`packages/protocol/src/groups/event.ts` documents that a slow consumer overflows and that disconnection loses events), so the connector's job is to turn that into a durable story for remote clients: keep per-session anchors, and on reconnect re-read the projection rather than assuming continuity.
- Dedupe table in a connector-owned SQLite file with `pending | done | unknown` statuses. A command recorded `pending` when the process died is reported `unknown` and reconciled by reading state, never retried blindly.
- Bounded outbox of frames produced while the control plane is unreachable, with an explicit retention policy (count and age) and a documented behaviour when it overflows: drop oldest, emit a resync marker, never silently continue.
- Local authority is preserved by construction: the connector holds no policy logic and can only call the endpoints the TUI calls.
- Key material is stored in a 0600 file under the Supercode state directory, following `packages/cli/src/services/service-registration.ts`.

**Patterns to follow:**
- `packages/client/src/solid/connection.ts` (reconnect loop, idle timeout, status vocabulary), `packages/cli/src/services/service-registration.ts` (0600 state file), `packages/simulation/src/control-server.ts` (bounded socket queues).

**Test scenarios:**
- Happy path: `supercode remote pair` prints a code, the code is approved from the web app, the connector stores the enrollment, and the next connect succeeds with a signed nonce.
- Happy path: connector starts, connects to a running local server, publishes a workspace and session snapshot, relays a prompt and returns the admission result.
- Edge case: the local server is not running — the connector reports a clear state and retries without spinning.
- Edge case: the pairing code expires before it is approved; the connector reports it and can start a new request.
- Edge case: the control plane is unreachable — events accumulate in the bounded outbox, and an overflow emits a resync marker rather than dropping silently.
- Error path: a replayed nonce, an expired nonce, and a signature from a rotated-away key each fail with distinct codes and no socket is admitted.
- Error path: a duplicate prompt with the same idempotency key returns the recorded outcome and does not admit a second inbox item.
- Error path: a command left `pending` across a connector restart is reported `unknown`, and the reconciliation read finds whether the effect landed.
- Integration: the local TUI stays fully functional while the connector is attached, and closing the connector does not disturb the TUI or the server.

**Verification:** A session driven entirely through the connector produces the same durable state as one driven from the TUI, and a machine paired through the connector survives a connector restart without re-pairing.

---

### U5. Relay, registry and client socket

**Goal:** The control plane's machine registry, workspace/session index, client socket, allowlisted relay, and per-client subscription management.

**Requirements:** R1, R2, R7, R14, R16

**Dependencies:** U4

**Files:**
- Create: `packages/control/src/registry/*`, `packages/control/src/relay/*`, `packages/control/src/socket/client.ts`
- Create: `packages/protocol/src/remote/groups/relay.ts`
- Test: `packages/control/test/registry.test.ts`, `packages/control/test/relay-allowlist.test.ts`, `packages/control/test/client-socket.test.ts`

**Approach:**
- The relay is a request router with an explicit method allowlist (D2). Anything outside the list is rejected at the control plane with a stable code; the machine independently rejects unknown methods.
- Index rows are written from machine snapshots and are never used for authorization. A `revision` counter per machine lets a client detect a stale index; a mismatch triggers a fresh snapshot rather than a merge.
- Requests carry the client's idempotency key through to the machine unchanged, so the machine-side dedupe is the single source of truth.
- Per-client subscription set with per-session message anchors; a client subscribes to a session and the control plane asks the machine for the forward window from that anchor, then streams live events.
- Bounded per-client outbound queue; overflow fails that client's subscription with `resync_required` rather than growing unbounded, mirroring the existing `SubscriberOverflowError` semantics (`packages/server/src/event-feed.ts`).
- Relay latency and error rate are the two metrics that matter; both are per-machine and per-method.

**Patterns to follow:**
- `packages/server/src/event-feed.ts` (bounded subscriber queues, overflow as a stream failure), `packages/server/src/cors.ts` (origin checks), `packages/protocol/src/groups/event.ts` (SSE framing conventions if any HTTP streaming is added later).

**Test scenarios:**
- Happy path: a client subscribes to a session, receives a live event, disconnects, reconnects with its last message anchor, and refetches forward with no duplicate and no gap.
- Edge case: two clients subscribe to the same session and both receive the same ordered events.
- Edge case: a machine reconnects with a newer index revision and clients are told to refetch rather than merging.
- Error path: a method outside the allowlist is rejected with a stable code and no frame reaches the machine.
- Error path: a client that stops reading overflows its queue, is failed with `resync_required`, and does not degrade other clients.
- Integration: a request for a machine owned by another account returns not-found, and the audit record names the attempted target.

**Verification:** With two machines paired, a client request routes to the correct machine and never to the other.

---

### Phase B — Web and mobile apps

### U6. Shared app foundation

**Goal:** The shared, platform-neutral layer: typed remote client, reconnect transport, credential storage abstraction, and the query layer.

**Requirements:** R9, R10, R19, R20, R22

**Dependencies:** U5

**Files:**
- Create: `packages/remote-client/package.json`, `packages/remote-client/src/*`
- Test: `packages/remote-client/test/transport.test.ts`, `packages/remote-client/test/anchor-store.test.ts`

**Approach:**
- Reuse the generated remote client from `@supercode/client/remote`; the promise transport is already fetch-based and browser-clean, so it runs unchanged in React DOM and React Native.
- Port the reconnect semantics from `packages/client/src/solid/connection.ts` rather than inventing new ones: `connecting | connected | reconnecting`, idle timeout against a keepalive, a foreground threshold for the post-suspension half-open case, and bounded history.
- Socket lifecycle is driven by an injected lifecycle adapter: `AppState` on native, `visibilitychange` on web. Nothing in this package may import Expo or DOM APIs.
- TanStack Query v5 for server state with `focusManager` and `onlineManager` wired to the same adapter, so a suspension reconciles by refetch instead of trusting missed events.
- Credential storage behind a small interface with three implementations: Keychain/Keystore (native), httpOnly cookie (web, no token in JS), and in-memory (tests).
- The anchor store is explicit: a map of `machineID/sessionID → last message ID`, persisted per platform, and the input to every reconnect.

**Patterns to follow:**
- `packages/client/src/solid/connection.ts`, `packages/client/src/shared-events.ts`, `packages/client/src/promise/generated/client.ts`.

**Test scenarios:**
- Happy path: connect, receive events, disconnect, reconnect, resume forward from the stored message anchor.
- Edge case: a half-open socket after a simulated suspension is detected by the idle timeout and reconnected.
- Edge case: the anchor store survives a process restart and an anchor for a deleted session is discarded.
- Error path: an unauthorized response clears credentials and surfaces a signed-out state instead of retrying.
- Error path: `resync_required` marks the session stale and triggers a snapshot refetch rather than an incremental apply.
- Integration: the package bundles for both `--target=browser` and React Native without importing Node, Bun, Expo or DOM APIs.

**Verification:** The shared layer is provably platform-neutral: a bundling test asserts no Expo, DOM or Node built-in reaches the native entry.

---

### U7. Web app: login, pairing and browsing

**Goal:** The web app shell — sign in, approve a pairing request, browse machines, workspaces and sessions, with honest offline and error states.

**Requirements:** R1, R2, R9, R12

**Dependencies:** U6

**Files:**
- Create: `packages/remote-app/*` (Expo Router app: routes, layouts, platform files)
- Create: `packages/remote-ui/*` (shared screens and components)
- Test: `packages/remote-app/test/browse.test.tsx`

**Approach:**
- The app is one Expo Router project; the web build is an export served by the control-plane container (or a static container) at the app's public URL. Verify the exact Expo Router web output mode against SDK 57 docs during this unit — see the open question below.
- Screens are written once in `packages/remote-ui` against React Native primitives; the only platform-specific files are the outermost layout and any DOM-only affordance such as keyboard shortcuts.
- Offline and error states are first-class from this unit onward: a machine that is offline renders as offline with a last-seen time and an explanation, not as an empty list.
- Pairing approval lives here: a signed-in user enters the human code, sees the machine name and key fingerprint, and approves or rejects.

**Patterns to follow:**
- The TUI's honesty conventions in `docs/workflows.md` (freshness stated, a missed connection never rendered as failure).

**Test scenarios:**
- Happy path: sign in, see two paired machines, select a workspace, see its sessions.
- Edge case: no machines paired yet — the empty state explains the pairing command.
- Edge case: a machine that has been offline for a week still appears with its last-seen time.
- Error path: an expired session returns the user to sign-in without losing the current route.
- Integration: approving a pairing request makes the machine appear without a manual refresh.

**Verification:** The web build loads over HTTPS from a local control plane and completes login and browsing with no console errors. The deployed-backend variant is U18's.

---

### U8. Mobile app: login, secure storage, lifecycle and deep links

**Goal:** The installable iOS/Android app with Keychain/Keystore credentials, AppState-driven connection lifecycle, and deep-link routes ready for notifications.

**Requirements:** R9, R10, R12

**Dependencies:** U6, U7

**Files:**
- Modify: `packages/remote-app/app.json` / `app.config.ts` (scheme, bundle identifiers, entitlements, associated domains)
- Create: `packages/remote-app/eas.json`, mobile-specific lifecycle adapter
- Test: `packages/remote-app/test/lifecycle.test.ts`

**Approach:**
- Development builds via EAS (Expo Go cannot deliver the required native behaviour, and push is unavailable in Expo Go on Android since SDK 53).
- **This unit must also produce a real installable artifact**, not only a dev build: an EAS production profile signed for both platforms and installed from internal distribution on a physical device. Store submission is post-release, but "installable mobile app" is a first-release requirement and a development build does not satisfy it.
- Credentials in `expo-secure-store`; the ~2 KB practical value limit means tokens only, never content. No token is ever written to `AsyncStorage`.
- Connection lifecycle: close on `background`/`inactive`, reconnect on `active`, reconcile by refetch. Background sockets are not attempted — the platform documentation is unambiguous and the product must not pretend otherwise.
- Deep-link routes are defined now — the approvals inbox with `machine`/`session` filters, and `machine/:machineID/session/:sessionID` — even though notifications arrive in U16, so the notification unit is wiring rather than restructuring.
- Hide session content when the app enters the background so the app-switcher snapshot does not leak it.
- iOS requires a paid Apple Developer account; Android does not. Both are release-blocking for the store builds, not for development builds.

**Patterns to follow:**
- The lifecycle semantics already encoded in `packages/client/src/solid/connection.ts` (`foregroundIdleThreshold`, status vocabulary).

**Test scenarios:**
- Happy path: sign in on a device, browse machines, force-quit, relaunch, and land signed in with the anchor store intact.
- Edge case: backgrounding during a live stream closes the socket; returning reconnects and catches up from its anchor.
- Edge case: network switch (Wi-Fi to cellular) reconnects within the backoff budget.
- Error path: credentials revoked server-side surfaces a signed-out state on next use, not an infinite retry.
- Integration: the deep link `machine/…/session/…` opens the correct session from a cold start, and the inbox deep link opens the approvals inbox filtered to that machine and session.

**Verification:** A signed production build installs on a physical iOS and Android device from internal distribution and completes login and browsing against a local control plane. The deployed-backend variant is U18's.

---

### U9. Session start, prompt and live transcript

**Goal:** The core loop on both clients: pick a workspace, start or continue a session, send a prompt, watch the transcript stream.

**Requirements:** R3, R4, R7, R14

**Dependencies:** U7, U8

**Files:**
- Create: `packages/remote-ui/src/session/*`
- Modify: `packages/control/src/relay/*` (implement the session methods declared in U1's contract)
- Test: `packages/remote-ui/test/transcript.test.tsx`, `packages/control/test/session-relay.test.ts`

**Approach:**
- Creating a session uses the local `session.create` with the chosen location; the client sends an opaque workspace ID that the machine resolves, never a path.
- Prompts carry the client-generated message ID as the idempotency key (D8). A retry after a network failure therefore cannot double-admit, because core already reconciles the inbox item.
- The transcript renders from the message projection in both cases: a reconnect refetches forward from the client's last message anchor, and a cold open fetches the newest page then pages backward. One rendering path for both, which is what makes reconnect cheap.
- Message rendering reuses `@supercode/schema` types (`session-message.ts`, `tool.ts`, `file-diff.ts`) so the client and the machine agree by construction.

**Patterns to follow:**
- `packages/protocol/src/groups/session.ts` (`session.prompt` payload with optional `id`), `packages/protocol/src/groups/message.ts` (message cursor pagination), `packages/tui/src/util/diff.ts` and `packages/tui/src/prompt/content.ts` for pure text helpers that can be lifted into a shared package.

**Test scenarios:**
- Happy path: start a session in a workspace, send a prompt, see assistant output and a tool call stream in.
- Edge case: send the same prompt twice with the same message ID — the second returns the first outcome and the transcript shows one message.
- Edge case: a prompt sent while the session is busy queues rather than failing, and the queued state is visible.
- Error path: the machine goes offline mid-prompt — the client shows `unknown`, and on reconnect the transcript shows whether the prompt was admitted.
- Integration: a session started from the web app is immediately visible and continuable from the mobile app.

**Verification:** The same prompt sent from web and from mobile lands in one transcript with one durable inbox item.

---

### Phase C — Session interaction

### U10. Live activity: tools, subagents, workflows

**Goal:** Surface tool calls with collapsible output, subagent and workflow rows, and status transitions, using the orchestration surface that already exists.

**Requirements:** R4

**Dependencies:** U9

**Files:**
- Create: `packages/remote-ui/src/activity/*`
- Test: `packages/remote-ui/test/activity.test.tsx`

**Approach:**
- Tool calls come from the message stream; subagent and workflow rows come from `task.list` and `workflow.list`, which already exist (`packages/protocol/src/groups/orchestration.ts`).
- Status vocabulary follows the repository's existing state words (`running`, `waiting`, `blocked`, `done`, `failed`, `cancelled`, `interrupted`) rather than new ones (`docs/workflows.md`).
- Long tool output is truncated with an explicit affordance to fetch the full value, matching the machine's own truncation policy.
- Freshness is labelled: rows that have not moved for a while say so, and a disconnected client says it is disconnected.

**Patterns to follow:**
- `docs/workflows.md` workflow-panel conventions; `packages/protocol/src/groups/orchestration.ts`.

**Test scenarios:**
- Happy path: a turn with three tool calls renders three rows with status and duration.
- Edge case: a subagent that is still running after the parent turn completes stays visible as running.
- Edge case: a workflow with phases renders phase grouping and per-task state.
- Error path: a failed task row shows the failure state and does not render as an in-progress spinner.
- Integration: killing the socket mid-turn leaves rows frozen with a disconnected banner rather than showing them as failed.

**Verification:** A workflow run started from the TUI is visible and correctly stated in the web app.

---

### U11. Stop, interrupt and queued input

**Goal:** Stop running work and see or cancel queued input, with safe retry semantics.

**Requirements:** R3, R8, R14

**Dependencies:** U10

**Files:**
- Create: `packages/remote-ui/src/session/controls.tsx`
- Test: `packages/control/test/interrupt-race.test.ts`

**Approach:**
- Stop relays `session.interrupt`, which already returns `interrupted: false` for an idle no-op, making it safe to retry without a special protocol.
- Queued input uses `session.inbox.list` and `session.inbox.cancel`, both of which exist.
- The distinction between "stopped" and "nothing was running" must be visible: the first is an outcome, the second is a no-op, and the repository already models that difference.
- Cancellation races are handled by treating the machine's response as authoritative and re-reading session state after any interrupt, rather than assuming the local optimistic view.

**Patterns to follow:**
- `packages/protocol/src/groups/session.ts` (`session.interrupt` semantics), `packages/core/src/session/inbox.ts`.

**Test scenarios:**
- Happy path: stop a running turn; the client shows interrupted and the transcript reflects the interrupt.
- Edge case: stop an idle session — the client reports "nothing was running" rather than an error.
- Edge case: two clients press stop at the same time; both get a consistent result and neither errors.
- Error path: stop during an approval wait releases the execution claim, matching local behaviour.
- Integration: a prompt queued behind the interrupted turn remains queued and can be cancelled individually.

**Verification:** Stopping from the mobile app while the TUI is attached leaves the TUI in a consistent, correct state.

---

### U12. Approvals

**Goal:** A cross-machine approval inbox, the answer flow, and reconciliation with the machine's authoritative pending state.

**Requirements:** R6, R15

**Dependencies:** U9

**Files:**
- Create: `packages/remote-ui/src/approvals/*`, `packages/control/src/relay/approval.ts`
- Test: `packages/control/test/approval-concurrency.test.ts`, `packages/control/test/approval-reconcile.test.ts`

**Approach:**
- Pending requests come from `permission.request.list` and the live `permission.asked` event; both already exist. Both are ephemeral — pending state is in-memory and does not survive a restart — so the list endpoint is the only source of truth and the event is only a prompt to refetch.
- **A deployment that wants remote approvals must configure a plugin `permission.evaluate` hook that can return `ask`.** In this fork `ask` has no other producer (`packages/core/src/permission.ts`, `docs/upstream.md`). U12 therefore includes a small reference hook shipped with the connector's documentation and a check that the approval path is exercisable in the deployment, because otherwise the approval inbox is permanently empty and the acceptance test cannot pass.
- Answers relay `session.permission.reply` (payload field `decision`) with `once | always | reject`. The machine is the arbiter. The control plane does not decide the winner.
- The loser of a concurrent answer receives a stable `already_resolved` code and the UI updates to the resolved state rather than showing an error.
- Staleness: because pending requests are process-local, a machine restart clears them. The control plane marks index rows `unknown` on machine reconnect and re-reads the pending list before rendering. A request that is no longer listed is shown as no-longer-pending and cannot be answered.
- `always` is offered only when the machine's request carries a `save` set, so a remote client cannot widen policy beyond what the local ruleset proposed. This is the enforcement point for D5.
- Rejecting cascades locally: `reply("reject")` auto-rejects every other pending request for the same session (`packages/core/src/permission.ts`), so the client must reconcile the whole session's approval list after a rejection rather than updating one row.
- **Deep-link targets are per notification kind, and both routes exist before notifications do.** An approval notification opens the approvals inbox filtered to that machine and session; a completion or failure notification opens the session itself. Both route shapes (`inbox?machine=…&session=…` and `machine/:machineID/session/:sessionID`) are defined in U8 so U16 is wiring, not restructuring.

**Patterns to follow:**
- `packages/core/src/permission.ts` (`evaluate`, `ask`, `reply`, `forSession`), `packages/schema/src/permission.ts` (`Reply`, `Request.save`).

**Test scenarios:**
- Happy path: a pending approval appears in the inbox, is answered `once`, and the turn continues.
- Edge case: two clients answer the same request simultaneously — one succeeds, the other receives `already_resolved`, and both converge on the same resolved state.
- Edge case: a request that disappeared because the machine restarted is shown as no-longer-pending and cannot be answered.
- Edge case: rejecting one request in a session with three pending requests clears all three in the client, matching the machine's cascade.
- Error path: an answer for a request from another account's machine is rejected as not-found.
- Error path: `always` is not offered when the request carries no `save` set. The machine would treat a stray `always` as a plain approval without saving (`packages/core/src/permission.ts`), so the refusal is the control plane's own policy and is stated as such rather than presented as a machine error.
- Error path: a deployment with no `permission.evaluate` hook produces no asks, and the inbox reports "no approvals configured" rather than appearing broken.
- Integration: answering from mobile while the TUI shows the same request leaves the TUI's dialog resolved, not orphaned.

**Verification:** No sequence of remote answers can widen the local permission ruleset.

---

### Phase D — Review and switching

### U13. Diff review

**Goal:** Per-file change review for a turn range, on both clients, without downloading the repository.

**Requirements:** R5

**Dependencies:** U9

**Files:**
- Create: `packages/remote-ui/src/diff/*`
- Test: `packages/remote-ui/test/diff.test.tsx`

**Approach:**
- Data comes from `session.diff`, which already returns structured `FileDiff.Info[]` for a turn range and handles the active-session working-copy case (`packages/protocol/src/groups/session.ts`, `packages/core/src/session/diff.ts`).
- Rendering is a patch view over the structured diff, with unified layout on mobile and a split option on wide screens. Pure patch helpers can be lifted from `packages/tui/src/util/diff.ts` into a shared package rather than reimplemented.
- Large diffs paginate per file; the client never fetches whole files unless the user asks.
- Binary and image changes render as a labelled placeholder in the MVP.
- The diff pane must state which turn range it is showing, because the endpoint's range semantics are turn-based and not obvious.

**Patterns to follow:**
- `packages/tui/src/util/diff.ts` (`splitPatchHunks`, `splitAddedPatch`, `truncatePatch`), `packages/schema/src/file-diff.ts`, `packages/tui/src/feature-plugins/system/diff-viewer.tsx` for the interaction shape.

**Test scenarios:**
- Happy path: a turn that changed three files renders three entries with correct add/remove counts and hunks.
- Edge case: a turn with no changes renders an explicit empty state, not a blank pane.
- Edge case: a very large diff paginates and does not block the transcript.
- Edge case: the active session's diff compares against the working copy and is labelled as such.
- Error path: a diff range spanning a location change is rejected by the machine and surfaced as an explanation, not a crash.
- Integration: a real coding task run from the TUI shows the same diff remotely that the TUI shows locally.

**Verification:** The acceptance test's "real coding task whose diff and test result are visible remotely" is satisfied by this unit plus U19.

---

### U14. Multi-client presence and client switching

**Goal:** Two clients on one session both stay correct, and a client can take over the view without disturbing work.

**Requirements:** R7

**Dependencies:** U9, U12

**Files:**
- Create: `packages/control/src/relay/presence.ts`
- Create: `packages/remote-ui/src/session/presence.tsx`
- Test: `packages/control/test/presence.test.ts`

**Approach:**
- Presence is advisory, not ownership: clients announce the session they are viewing, and the UI shows "also open on iPhone" style indicators. Nothing is locked.
- Prompt submission is already serialized by durable inbox admission, so concurrent prompts queue rather than conflict; the remote layer must not add a second locking mechanism.
- The one place arbitration is needed is approvals, which U12 already handles at the machine.
- A client taking over means: refetch the message window from its anchor, adopt the newest anchor, and drop any optimistic local state. This must be tested because it is the classic source of duplicated messages.

**Patterns to follow:**
- `packages/schema/src/session-inbox.ts` (durable admission ordering), `packages/client/src/solid/data.ts` (event → projection patterns to mirror conceptually).

**Test scenarios:**
- Happy path: two clients viewing one session both receive the same ordered events and show the same transcript.
- Edge case: both clients prompt within the same second; both prompts are admitted in order and both transcripts agree.
- Edge case: one client takes over after being offline — it adopts the newest anchor and shows no duplicates.
- Error path: a client whose anchor was invalidated by a committed revert resyncs instead of rendering a partial transcript.
- Integration: web and mobile on the same session for a full turn, then both reconnect, and both converge on identical state.

**Verification:** No sequence of concurrent client actions produces a divergent transcript.

---

### Phase E — Durability, notifications, hardening, deployment

### U15. Replay, anchor gaps and backpressure

**Goal:** Make reconnect and replay correct under loss, restart and overflow, and make every gap explicit.

**Requirements:** R7, R16, R18

**Dependencies:** U5

**Files:**
- Modify: `packages/control/src/socket/client.ts`, `packages/control/src/relay/*`
- Modify: `packages/remote/src/*` (anchor persistence and gap reporting)
- Test: `packages/control/test/replay-gaps.test.ts`, `packages/remote/test/gap-resync.test.ts`

**Approach:**
- The client's replay anchor is the last message it holds (`SessionMessage.ID`, resolved server-side to a `seq`). This is a **new** mechanism, not a reuse: the TUI's own reconnect rehydrates `session.active`, locations, VCS and projects and then applies live events by identity — it never resolves a last-message anchor (`packages/client/src/solid/data.ts`). The anchor-forward refetch is what makes a cold or long-absent client cheap, and it needs its own tests.
- Three failure shapes must each be distinguishable: a machine that cannot serve the anchor (deleted session, a message pruned by a committed revert) — `resync_required` with a distinct reason; a client that overflowed its queue — `resync_required`; and a control plane that lost its anchor copy — **transparent to any client that still holds its own anchor**, since the client's copy is authoritative, and a `resync_required` only for a cold client that has neither.
- Out-of-order and duplicate event handling is defensive at the client: live events are applied by identity, anything already covered by the refetched window is discarded, and a detected gap triggers a refetch rather than a merge.
- Compaction is not a gap: `SessionStore.messages` returns the full `session_message` row set with no checkpoint filter (`packages/core/src/session/store.ts`); the checkpoint boundary applies to context assembly, not to this read. The case that does require a resync is a committed revert, which deletes messages at and after its boundary.
- The connector's outbox retention policy is explicit and documented, and an overflow emits a marker so the client knows its window is incomplete.

**Patterns to follow:**
- `packages/client/src/solid/data.ts` (rehydration after `server.connected`), `packages/core/src/session/store.ts` (`messages` cursor resolution), `packages/server/src/event-feed.ts` (overflow semantics).

**Test scenarios:**
- Happy path: a client holding messages up to anchor A reconnects, refetches forward from A, and receives the rest once, in order.
- Edge case: duplicate live events are applied once.
- Edge case: a live event referencing a message the client does not hold triggers a refetch, and the resulting transcript matches the machine's.
- Edge case: a completed compaction between the anchor and head returns a consistent transcript with no resync.
- Edge case: a committed revert at the anchor forces `resync_required` with the revert reason, not a corrupt transcript.
- Error path: a machine that restarted and lost the session produces `resync_required` and the client shows the session as gone rather than empty.
- Integration: kill the connector mid-turn, restart it, and the client converges with no duplicates and no missing steps.

**Verification:** An adversarial event sequence (duplicates, a gap, a compaction, a revert) never produces a silently wrong transcript.

---

### U16. Push notifications

**Goal:** Approvals and completion reach a backgrounded phone, carry no content, and open the right session.

**Requirements:** R10

**Dependencies:** U12, U14 (presence is what suppresses a notification for the session you are already reading)

**Files:**
- Create: `packages/control/src/push/*`, `packages/remote-app/src/notifications/*`
- Test: `packages/control/test/push-payload.test.ts`

**Approach:**
- The machine emits signals (approval pending, turn finished, session failed) from events it already produces; the control plane fans them out to registered devices. Signals carry `{machine_id, session_id, kind}` and nothing else.
- Transport is the Expo push service for the first release (FCM and APNs credentials are still required for the platform tokens); direct FCM/APNs is documented as the switch when the payload needs to be richer or the service must be removed from the path.
- Notification copy is generic ("Supercode — approval needed"). Lock-screen previews on iOS are a user setting, so the app must not rely on the OS to hide content; the payload is the control.
- Suppression: do not notify a session the user is actively viewing on any device. Presence from U14 provides this.
- Tap handling uses the route shape fixed in U8, covering both cold start and live tap.
- Device tokens are per `login_session` so revoking a device also stops its notifications, and `DeviceNotRegistered` responses disable the registration.

**Patterns to follow:**
- `packages/schema/src/session.ts` (`outcome`, `time.idle`) as the source of completion signals.

**Test scenarios:**
- Happy path: an approval raised while the phone is backgrounded produces a notification whose tap opens that session.
- Edge case: the same approval does not notify a device that is currently viewing the session.
- Edge case: a completion notification arrives for a session the user already read — it is not sent.
- Error path: an invalid or unregistered push token disables the registration and does not retry forever.
- Error path: the push provider is unavailable; the in-app inbox still shows the approval and no user-visible error is raised.
- Integration: revoking a `login_session` stops its notifications on the next send.

**Verification:** A notification payload inspected on the wire contains no prompt text, tool output, file path or session title.

---

### U17. Security hardening and tenant isolation

**Goal:** Close the security surface: rate limits, audit, redaction, tenancy tests, `metadata_only` mode, and credential lifecycle.

**Requirements:** R13, R17, R18, R21

**Dependencies:** U5, U15

**Files:**
- Create: `packages/control/src/security/*`, `packages/control/src/audit/*`
- Test: `packages/control/test/tenant-isolation.test.ts`, `packages/control/test/rate-limit.test.ts`, `packages/control/test/log-redaction.test.ts`, `packages/control/test/metadata-only.test.ts`

**Approach:**
- Tenancy: a generated test matrix that, for every relayed method and every account-scoped read, asserts not-found for another account's machine. This is the unit that makes R13 real rather than aspirational.
- Logging: structured logs with a field allowlist; a test asserts that a relayed prompt, tool output and diff never appear in any log line.
- Rate limits on pairing attempts, login attempts, socket connections, and relayed requests, with a bounded counter table.
- Audit: every relayed command and every credential lifecycle event writes an audit row with actor, action, target and result — never payloads.
- `metadata_only` per machine: the connector refuses to relay content-bearing methods and reports the restriction to clients, which render a "content unavailable by policy" state. This is the honest answer for a user who wants the E2EE property before E2EE exists.
- Credential lifecycle: machine key rotation, client device revocation, and unpairing, each with a defined effect on active sockets (close, and tell the clients why).

**Patterns to follow:**
- `packages/server/src/cors.ts` and `packages/server/src/middleware/authorization.ts` for origin and credential checks; `packages/server/src/request-tracing.ts` for correlation ids.

**Test scenarios:**
- Happy path: an authorized request succeeds and writes exactly one audit row.
- Edge case: a request for another account's machine returns not-found, writes an audit row naming the target, and leaks no existence information.
- Edge case: rate limits trip independently for pairing, login and relay, and reset after the window.
- Error path: a revoked machine key cannot reconnect, and its active socket is closed with the revocation close code.
- Error path: with `metadata_only` on, a content-bearing method is refused locally and the client shows the policy state rather than an empty transcript.
- Integration: a fuzz pass over relayed parameters cannot reach a method outside the allowlist or a path-bearing parameter.

**Verification:** The tenancy matrix passes for every relayed method, and the redaction test proves payloads never reach logs.

---

### U18. Coolify deployment, migrations, backups and rollback

**Goal:** A single-host Coolify Compose deployment with Postgres, migrations, backups, a tested restore, and a rollback path that survives a rollout interrupting live connections.

**Requirements:** R12, R17, R18

**Dependencies:** U15, U16, U17

**Files:**
- Create: `deploy/coolify/docker-compose.yaml`, `deploy/coolify/Dockerfile.control`, `deploy/coolify/Dockerfile.web`, `deploy/coolify/.env.example`
- Create: `docs/deployment.md` (domains, env, backups, restore drill, rollback runbook)
- Test: `packages/control/test/migration-lock.test.ts`, plus the restore drill recorded in `docs/deployment.md`

**Approach:**
- See "Deployment on Coolify" below for the concrete configuration and the items that must be verified rather than assumed.
- Migrations run in a dedicated one-shot `migrate` service marked `exclude_from_hc: true`, ordered after Postgres with the health-gated `depends_on` form, guarded by the advisory lock from U1. Coolify's post-deployment command is not used as the migration gate because its failure does not fail the deployment, and the pre-deployment command is not used because the running container cannot know the incoming image's schema expectations.
- The schema-version guard lives in the new image: the entrypoint refuses to start when the database's recorded schema version is newer than the image understands. This is what makes a rollback safe, and it runs on every boot rather than only during a deployment.
- Health/readiness are wired to the compose healthcheck (`GET /readyz` for `control`); Traefik removes unhealthy containers from routing, so a bad rollout does not serve traffic.
- Rollback is a redeploy of the previous commit SHA through the normal deployment path; the Coolify rollback button is treated as a convenience with an open reliability caveat, and the working procedure is recorded in `docs/deployment.md`.
- The proxy's long-lived-connection settings are part of the deployment, not an afterthought: the heartbeat interval and the proxy read timeout are configured together, and the deployment doc records the value used.
- Reconnect behaviour during a rollout: machine sockets and client sockets are expected to drop abruptly. The connector's bounded outbox and the client's anchor replay make this a reconnect, not a lost turn. This is explicitly tested in U19.
- Single-host availability limits are documented: a redeploy is a short outage of the control plane (not of local execution), and host failure is an outage until the host returns. The mitigation is architectural — local work continues and the connector buffers — not a claim of high availability.

**Patterns to follow:**
- `packages/server/src/process.ts` readiness handling; `packages/cli/src/database-path.ts` for data-directory conventions (the control plane uses Postgres, not that path).

**Test scenarios:**
- Happy path: a clean deploy applies migrations, passes readiness, and serves the app over HTTPS.
- Edge case: a migration fails; the previous container keeps serving and readiness never flips.
- Edge case: two control-plane containers start concurrently during a rollout and the migration lock serializes them.
- Error path: the database is unreachable at start; the container stays not-ready and is not promoted.
- Integration: a backup is taken, the database is destroyed, the restore procedure from `docs/deployment.md` is executed, and all accounts, machines and indexes are present afterwards.
- Integration: redeploying the control plane during an active session reconnects every client and repeats no executed command.

**Verification:** The restore drill is executed at least once against a scratch database and its result recorded in `docs/deployment.md`.

---

### U19. Cross-machine, cross-account acceptance on the real deployment

**Goal:** The end-to-end acceptance the brief specifies, run against a real Coolify deployment.

**Requirements:** R1–R18

**Dependencies:** U18

**Files:**
- Create: `docs/deployment.md` (acceptance record), `packages/control/test/acceptance/*`
- Test: the acceptance script and its recorded result

**Approach:**
- Scripted where possible so it is repeatable, manual where the platform requires a real device (push notification delivery, app suspension, installing a release artifact).
- The script covers: pair two machines to one account; **run a real coding task on one machine** — a small change to a repository with a test command — and from the web app and the mobile app watch it run, open the diff, and read the test result; continue the session from the other client; answer an approval from mobile while the TUI shows the same request; **have two clients answer the same approval at once** and confirm one wins with `already_resolved` for the loser; disconnect both clients mid-turn; redeploy the control plane; reconnect and verify no command repeated and no transcript divergence; then verify a second account sees none of it.
- The mobile leg is run from the **signed production build installed from internal distribution**, not from a development build, because "installable mobile app" is the requirement being accepted.
- Failure modes are recorded, not just passes — particularly the "unknown outcome" path from U4 and the `resync_required` paths from U15.

**Test scenarios:**
- Happy path: the full sequence above passes on a real deployment.
- Happy path: a real coding task's diff and its test command output are readable from the web app and from the mobile app.
- Edge case: the client refreshes mid-turn and the transcript is unchanged.
- Edge case: the machine sleeps and wakes; the client reconnects and catches up.
- Edge case: the local server restarts during a remote turn; the client sees the interruption and the re-asked approval rather than a hang.
- Error path: an acknowledgement is lost after the command executed — the client shows the outcome from the read-back, not a duplicate execution.
- Error path: a credential is revoked mid-connection — the client is signed out cleanly and local work continues.
- Error path: two clients answer one approval simultaneously — exactly one answer applies and the other client is told it was already resolved.
- Integration: two accounts, two machines, no cross-visible data, verified by direct API attempts as well as UI inspection.
- Integration: the local TUI continues working throughout a control-plane outage and the remote client catches up afterwards.

**Verification:** The acceptance record in `docs/deployment.md` shows every scenario with its observed result and the date and revision it was run against.

---

## Deployment on Coolify

> Verified against Coolify v4.4.6 (released 2026-10-09) and the current Coolify documentation on 2026-10-13. Items marked **[verify]** are not guaranteed by the documentation and must be confirmed on the running instance before the first deploy.

### Topology

One Coolify host running a **Compose application** (git source, Compose build pack):

| Service | Role | Exposure |
| --- | --- | --- |
| `control` | Control-plane API, machine socket, client socket, notification fan-out | Public HTTPS via the Coolify proxy, domain mapped to the container's internal port |
| `web` | The exported universal web build, served as static files | Public HTTPS; may be a path on the `control` domain or its own domain |
| `postgres` | Accounts, registry, index, anchors, audit | Private network only |
| `migrate` | One-shot migration container, `exclude_from_hc: true` | None |
| `redis` | **Not in the MVP.** Coolify's scheduled database backup workflow does not cover Redis, so adding it also adds a backup story. | — |

### Compose and Coolify integration

- The compose file lives in the repository and Coolify locates it via **Base Directory** plus **Docker Compose Location** (the path is relative to the base directory). `deploy/coolify/docker-compose.yaml` is the file.
- Coolify parses the definition and injects the container names, labels, volume names, networks and proxy configuration it needs. Do **not** hand-write proxy labels in the default mode; only **Raw** mode requires that, and Raw mode is not used here.
- Domains are configured in the Coolify UI per service, and the port in a domain value is the **internal container port**, not a published host port. Services must not declare `ports:` — Compose services in the stack reach each other by service name and internal port on the resource-specific network.
- Coolify's magic variables are how generated credentials reach the containers. The `<ID>` is the compose service name normalized with underscores, and reusing the same complete variable name returns the same stored value to every service:
  - `${SERVICE_PASSWORD_64_POSTGRES}` for the database password,
  - `${SERVICE_REALBASE64_64_CONTROL}` for `SESSION_SECRET`,
  - `${SERVICE_FQDN_CONTROL}` / `${SERVICE_URL_CONTROL}` for the public hostname and URL.
- Any `${VAR}` in the compose file causes Coolify to create `VAR` under the resource's Environment Variables, and `${VAR:?}` prevents deployment until a value is entered. This is the mechanism for `PUBLIC_BASE_URL` and the push credentials.
- **There is no `.env` file convention for user Compose applications on Coolify.** `deploy/coolify/.env.example` exists as repository documentation of the required variables and is deliberately **not** consumed by the deployment; the values are entered in Coolify's Environment Variables UI (or resolved from the magic variables above). The file contains no credentials and never will.

### Domains, HTTPS and long-lived connections

- Traefik is Coolify's default proxy (v3.7 in current configs); Caddy is available and documented as experimental. Traefik is the assumption here.
- WebSocket upgrades work with Traefik's standard HTTP routing and need no special configuration. **SSE and long-lived requests are the real risk: Traefik's default read timeout is 60 seconds**, and Coolify's own troubleshooting documentation names this as the cause of gateway timeouts. Two mitigations, both applied:
  1. A heartbeat well inside any plausible timeout — the existing server already emits a 15-second SSE heartbeat (`packages/server/src/handlers/event.ts`), and the control plane's socket heartbeat follows the same interval.
  2. Raising the proxy's responding timeouts on the Coolify server (`readTimeout`, `writeTimeout`, `idleTimeout`), which is a **server-level** change, not an app-level one. This is the single deployment configuration most likely to be missed, and it is the first thing to check if connections drop after a minute of quiet. **[verify]** on the running instance by holding a socket open across a quiet period longer than the default timeout.
- Path prefixes are stripped by the proxy by default; if the app is mounted under a path rather than a subdomain, either enable **Keep paths as-is** or make the app path-prefix aware. The plan assumes a dedicated subdomain for `control` to avoid the question entirely.
- The app must not assume it terminates TLS: absolute URLs are built from `PUBLIC_BASE_URL`, and forwarded-proto/host handling is confirmed end to end. **[verify]**
- No sticky sessions are documented for Coolify's built-in proxy, and none are needed while there is a single control-plane replica.

### Environment and secrets

`deploy/coolify/.env.example` (documentation only, no values):

```text
DATABASE_URL=postgres://USER:PASSWORD@postgres:5432/supercode_remote
PUBLIC_BASE_URL=https://remote.example.com
SESSION_SECRET=
PAIRING_TTL_SECONDS=600
ACCESS_TOKEN_TTL_SECONDS=900
REFRESH_TOKEN_TTL_DAYS=30
LOG_LEVEL=info
METRICS_ENABLED=false
PUSH_PROVIDER=expo
EXPO_ACCESS_TOKEN=
```

- Coolify distinguishes build-time and runtime variables per variable; every secret here is **runtime only**, and `SESSION_SECRET` and the database password are additionally marked as Docker BuildKit secrets if they ever need to be build-time.
- Prefer Coolify's generated `SERVICE_PASSWORD_*` / `SERVICE_REALBASE64_*` values over hand-entered ones, so credentials are never typed by a human and never stored in a repository.
- The web build receives only `PUBLIC_BASE_URL`; nothing secret is compiled into it.
- Staging and production use **environment-scoped shared variables** (`{{environment.DATABASE_URL}}` and friends) so the two environments cannot accidentally share a database or a signing secret.

### Migrations

Coolify exposes two documented hooks, and this plan uses one of them narrowly:

- **Pre-deployment command** runs inside the *currently running* container before the replacement is built or started. It is the wrong place for migrations: it is skipped on the first deployment, it targets the old image's tooling, and — decisively — the old container cannot know what schema version the *incoming* image expects.
- **Post-deployment command** runs inside the *newly deployed* container after the deployment is marked complete, and a failure there does **not** fail the deployment, which makes it unacceptable as a migration gate.

Migrations therefore run in a **dedicated one-shot `migrate` service** with `exclude_from_hc: true`, applying them under the advisory lock from U1. It is ordered after Postgres with `depends_on: condition: service_healthy` (the health-gated form, which does wait for readiness — plain `depends_on` only orders start). The control plane must still tolerate a database whose migrations have not finished, because the `migrate` service and the `control` service are separate containers: `control` stays not-ready on `/readyz` until the schema version matches, and that is what keeps a half-migrated deploy out of rotation.

The **rollback guard lives in the new image**, not in a pre-deployment hook: the `control` entrypoint and the `migrate` service compare the schema version recorded in the database against the version the image understands, and refuse to start when the database is newer than the image. That is what prevents rolling an older image back onto a migrated schema, and it is checked on every boot rather than only during a deployment.

### Health, resources, logs and environments

- Compose applications do **not** use Coolify's Healthcheck page; the check is declared in the compose file (or the image). `GET /readyz` is the check for `control`, and Traefik removes unhealthy containers from routing. `web` and `postgres` get their own checks.
- Resource limits go in the compose file (`cpus`, `mem_limit`) — the dashboard Resource Limits page is documented for applications and databases, and there is a community report that it does not apply to Compose resources. Starting point: `control` 1 vCPU / 1 GB, `postgres` 1 vCPU / 1 GB with a 20 GB volume. The two metrics that should drive any change are concurrent socket count and relay p50/p99 latency.
- Logs are read from the Coolify **Runtime Logs** view, and there is **no documented retention policy** for the built-in views. Structured JSON with the U17 field allowlist goes to stdout; if retention or alerting is needed, Coolify's log drains (Axiom, New Relic, or a Fluent Bit destination — one per server) are the documented path. Metrics retention defaults to 7 days.
- Staging and production are two environments in one Coolify project, with separate databases, separate domains, separate secrets, and the staging domain marked **Noindex** (which adds `X-Robots-Tag: noindex, nofollow` while leaving production indexable). A machine may be paired to both, which is how the U19 acceptance test is run safely.

### Backups and restore

- **Database backups** are Coolify's scheduled, engine-aware workflow: PostgreSQL uses `pg_dump --format=custom --no-acl --no-owner`, written locally under `/data/coolify/backups` with optional S3 upload and independent local/S3 retention. A stopped database skips its run, so the schedule is checked against the deployment cadence.
- **Storage-mount backups have no dashboard restore action** — they are archives for retrieval, not a restore path. This is another reason the control plane holds no durable state of its own and everything lives in Postgres.
- **Restore is a documented UI flow**: Import Backup on the target database, choose the source (upload, server path, or S3), review the file information and restore options, run it, and watch the restore output. PostgreSQL restores run in one transaction, and "Replace objects that already exist" is off by default for a single-database Postgres restore — so the drill must state explicitly whether it restores into an empty scratch database or replaces.
- The drill, recorded in `docs/deployment.md`: provision a scratch Postgres, restore the dump, confirm the schema version via the migration check, verify row counts for `account`, `machine`, `machine_key`, `session_index`, then point a staging control plane at it and confirm `/readyz` and a successful login. A backup that has not been restored is not a backup, and this drill is a release gate for U18 and is re-run at least quarterly.

### Rollback and rollout behaviour

- Coolify rollback deploys an **older retained image**; only commit and PR image tags are rollback targets, and retention is controlled by **Images to keep**. Rollback "does not reverse database migrations, restore persistent storage, or change external services" — which is why migrations must be forward-compatible with the previous release for one version.
- **Docker Compose applications do not get rolling updates.** Coolify's documented rolling-replacement path is for non-compose applications; Compose uses its own reconciliation, and there is **no documented automatic rollback for a Compose health failure**. Expect a short interruption on every redeploy.
- That interruption is acceptable here precisely because the architecture is built for it: local execution continues, the connector buffers, and clients replay from their anchor. The plan does not claim zero downtime and must not be sold as such.
- Because Compose rollback has open community reports of being unreliable, the documented rollback procedure is **redeploy the previous commit SHA through the normal deployment path** rather than relying on the rollback button, with the button as a convenience. **[verify]** which of the two works on the running instance, and record the answer in `docs/deployment.md`.
- The existing server notes an unfinished graceful-shutdown path for sockets (`TODO: Integrate graceful-shutdown socket tracking before clients migrate to this route.` in `packages/server/src/handlers/pty.ts`). The remote protocol must therefore assume abrupt closes on the machine side as well as the control-plane side, which U15's gap handling already covers.

### Availability limits of a single host (stated, not hidden)

- A redeploy is a short control-plane outage. Local execution continues; remote clients reconnect; the connector buffers.
- Host failure is an outage until the host returns. Nothing in the MVP is replicated, and Coolify does not support adding a second server to a Compose application with persistent storage.
- Docker Swarm is deprecated and slated for removal in Coolify v5, so it is not a scaling path. v5 is announced to bring native Compose replicas — re-verify rollout behaviour when it ships.
- Adding a second control-plane replica needs a shared fan-out channel (Redis) plus sticky routing for sockets, and Redis is not covered by Coolify's scheduled database backups. Deliberately out of scope until there is a demonstrated need.

---

## Observability, Compatibility and Rollback

**Observability.** Per-machine connection state and uptime; relay request rate, error rate and p50/p99 latency by method; reconnect count and `resync_required` reasons; approval latency (raised → answered); push delivery failures. Every relayed command writes an audit row with a correlation id shared by the client request and the machine request, so one id traces a command end to end. No metric carries content.

**Compatibility.** The remote protocol carries an explicit major/minor version in `hello` and `welcome`. The control plane accepts every minor version it has shipped and rejects a newer major with a stated reason. The connector and the apps are independently upgradeable: an old connector against a new control plane must work within a major version, and the control plane must be able to tell a too-old connector to upgrade rather than half-working. The local server API is not versioned by this plan — the connector pins a minimum server version and refuses to start against an older one.

**Rollback.** Image tags by commit SHA; a rollback redeploys the previous tag. Because content is not stored centrally, a rollback cannot lose session data — the machine remains the store of record. The only rollback risk is schema: migrations must be forward-compatible with the previous release for one version (additive columns, no destructive renames in the same release), which is a rule to be enforced in review rather than a hope.

---

## System-Wide Impact

- **Interaction graph:** The connector is a new client of the existing server API and must not perturb TUI behaviour; `packages/client` gains a `remote` entry point; `packages/cli` gains a command group; `packages/protocol` gains a second `HttpApi`; the root catalog gains Expo, React, TanStack Query and the app toolchain.
- **Error propagation:** Control-plane failures must never surface as session failures. The existing vocabulary — a missed connection is a connection state, not worker failure (`docs/workflows.md`) — is the rule, and U10/U15 enforce it in the UI.
- **State lifecycle risks:** Duplicate or lost events across reconnect; a stale index rendered as current; an approval answered after it was superseded; an idempotency record lost across a connector restart. Each has an explicit unit and test scenario.
- **API surface parity:** Every remote capability must exist locally first. The plan adds no capability to the product that the TUI cannot already do; it adds reach, not power. This is the property that keeps "local authority" honest, and it should be a review criterion for every unit.
- **Integration coverage:** Unit tests cannot prove reconnect across a real redeploy, push delivery to a suspended device, or cross-account isolation on a real deployment. U19 exists for exactly those.
- **Unchanged invariants:** The local server's bind behaviour, its database lock, its permission evaluation, its durable log format and its session execution model are all unchanged. The TUI's behaviour is unchanged. No new runtime call is made to any Anomaly/OpenCode-operated service.

---

## Risks & Dependencies

| Risk | Likelihood | Impact | Mitigation |
| --- | --- | --- | --- |
| Universal Expo web output is weaker than the web app needs | Medium | Medium | Shared layer with no Expo/DOM dependency makes a Vite web shell a contained swap; spike the web output mode in U7 before building screens on it |
| Expo Router web output mode for authenticated dynamic routes is not what the docs imply | Medium | Medium | Explicit spike in U7; fallback is serving the SPA export with a catch-all route, or a separate static container |
| Proxy defaults break long-lived connections | Medium | High | Explicit heartbeat and timeout configuration; a held-open connection test in U18; reconnect is designed for, so the failure mode is degraded, not broken |
| Relay latency makes approvals feel slow | Medium | Medium | Measure relay p99 from the first deploy; the socket path is direct with no polling |
| react-native-web compromises leak into the web experience | Medium | Low | Web-specific files allowed only at the outermost layout; the shared layer is tested for platform neutrality |
| Single-host control plane outage during a redeploy | High | Low | Local execution continues; connector outbox; cursor replay; documented as an accepted limit |
| Apple signing and FCM setup block the mobile release | Medium | High | Started in U8, not U16; both are calendar-time risks, not engineering ones |
| Idempotency gaps on non-prompt commands | Medium | Medium | Explicit `unknown` status and a read-back reconciliation path rather than blind retry (U4) |
| Permission model surprise: in this fork `ask` has no producer except a plugin `permission.evaluate` hook | High | Medium | Approvals are still real (`permission.request.list`, pending state, `Permission.reply`), but the plan must not assume tool calls commonly ask. U12 ships a reference `permission.evaluate` hook and a deployment check, because without one the approval inbox is permanently empty and the acceptance test cannot pass |
| Compose redeploys interrupt connections and Coolify provides no rolling update for Compose | High | Low | Designed for: connector outbox, client anchor replay, explicit reconnect states. Documented as an accepted limit rather than a claim of zero downtime |
| Compose rollback is not reliable per community reports; migrations are not reversed by rollback | Medium | High | Rollback procedure is "redeploy the previous commit SHA", not the rollback button; migrations must be forward-compatible for one version; the pre-deployment guard refuses to start an older image against a newer schema |
| Scope: 19 units is a multi-quarter program | High | Medium | Phased delivery with a usable slice at the end of each phase. Phase A+B is a demonstrable product but **not** the brief's first release, which requires approvals, diff review, replay, push and the Coolify deployment — that is Phases A–E through U18 |

### Effort ranges

Single experienced engineer, familiar with this repository. Ranges, not estimates.

| Phase | Units | Range |
| --- | --- | --- |
| A — Control plane and machine link | U1–U5 | 5–7 weeks |
| B — Web and mobile apps | U6–U9 | 5–7 weeks |
| C — Session interaction | U10–U12 | 3–4 weeks |
| D — Review and switching | U13–U14 | 2–3 weeks |
| E — Durability, notifications, hardening, deployment | U15–U19 | 4–6 weeks |
| **Total** | | **19–27 engineer-weeks**, plus app-store review calendar time |

---

## Open Questions

### Resolved During Planning

- *Does a web or mobile UI already exist to reuse?* No. Both were removed deliberately (`docs/upstream.md`); `dev:vite` runs the terminal TUI through a native module runner, not a browser renderer. What is reusable is the contract layer: `@supercode/schema`, `@supercode/protocol`, and the browser-clean generated client.
- *Is there an account or tenant model to extend?* No. The `account` tables in `packages/core/src/account/sql.ts` are upstream hosted-console remnants with no runtime consumer. Model the remote account separately.
- *Does the machine already have a durable replay mechanism the remote layer can reuse?* It has a durable event log with per-aggregate `Event.Seq` and a `log.synced` watermark, and a `session.log?after=&follow=` endpoint — but **event payload rows are not written by a default deployment** (`Bus.configured({persist})` is never enabled by the CLI-managed server), so `session.log` returns only the watermark. What the remote layer actually reuses is the durable **message projection**: `session_message` with its per-session `seq` and the cursor-paginated `session.messages` read. See D4.
- *Can the web/mobile client reuse the local API contract?* Partly. The generated transport is browser-clean and can be reused for the control-plane API, but the local API itself must not be exposed (D2).
- *Is a native mobile app required, or would a PWA do?* Native, per the brief and because iOS cannot deliver the required push behaviour to a PWA.

### Deferred to Implementation

- The exact Expo Router web output mode for authenticated dynamic routes — settled by a spike at the start of U7.
- The exact Coolify magic variables, proxy timeout settings, and which rollback affordance actually works for a Compose app — settled by a spike at the start of U18 against the running instance.
- Whether `session.diff` performance is acceptable for large turns over a relayed socket — measure in U13 and paginate or fetch over HTTP if not.
- Whether to enable `events.persist` on local servers to make `session.log` a full event-level replay channel. It is not required (D4 replays from the message projection), and it costs database growth on the user's machine, so it is a deliberate later decision rather than a default.
- Whether the connector should be supervised by a service manager (launchd/systemd) in the MVP or documented as a foreground process — decide when the pairing UX is built.
- The precise shape of the connector's outbox retention policy — a number chosen with real event rates in hand.

---

## Decisions Requiring Review

These are the places where the brief left a genuine fork and the plan has taken a position. Each is cheap to change now and expensive later.

1. **Trusted relay vs end-to-end encryption (A2, D6).** The plan chooses trusted relay with content in transit and never at rest, and reserves an encrypted mode in the envelope. The consequence is stated plainly: while connected, the control plane can read prompts, output and diffs. If that is unacceptable, E2EE must be pulled forward and it changes the browser client, notifications and search.
2. **One universal Expo app vs two UIs (A4, D9).** The plan chooses one app with a platform-neutral shared layer. If the web app is expected to be desktop-class from the first release, the alternative is a Vite web shell from the start, at the cost of a second UI surface.
3. **Android and iOS ship together (A5).** The plan assumes both, with a paid Apple Developer account and an FCM project as prerequisites. Deferring one platform would halve the mobile effort.
4. **Connector as a separate process (A6, D1).** The plan chooses a sidecar over embedding the link in the server. If operating a second process is unacceptable for users, the alternative is a server mode — with the trust and upgrade consequences described.
5. **Email + password accounts (A3).** If the deployment is meant for an organization, OIDC should be pulled into Phase A rather than deferred, because retrofitting identity changes the login flow, the device model and the audit trail.
6. **Single-host Coolify with stated availability limits (D10).** If a control-plane outage during a redeploy is unacceptable, the answer is a second replica plus Redis and sticky routing — deliberately out of scope until asked for.

---

## Sources & References

- **Repository:** `AGENTS.md`, `docs/architecture.md`, `docs/upstream.md`, `docs/workflows.md`, `docs/settings.md`, `README.md` (Security section)
- **Protocol and schemas:** `packages/protocol/src/api.ts`, `packages/protocol/src/groups/session.ts`, `packages/protocol/src/groups/event.ts`, `packages/protocol/src/groups/message.ts`, `packages/protocol/src/groups/permission.ts`, `packages/protocol/src/groups/orchestration.ts`, `packages/schema/src/event.ts`, `packages/schema/src/event-log.ts`, `packages/schema/src/permission.ts`, `packages/schema/src/session.ts`, `packages/schema/src/session-inbox.ts`, `packages/schema/src/file-diff.ts`, `packages/schema/src/pty-ticket.ts`, `packages/schema/src/project.ts`, `packages/schema/src/workspace.ts`, `packages/schema/src/worktree.ts`, `packages/core/src/workspace/driver.ts`, `packages/schema/src/location.ts`
- **Server:** `packages/server/src/process.ts`, `packages/server/src/service-status.ts`, `packages/server/src/event-feed.ts`, `packages/server/src/auth.ts`, `packages/server/src/middleware/authorization.ts`, `packages/server/src/cors.ts`, `packages/server/src/handlers/pty.ts`
- **Core:** `packages/core/src/bus.ts`, `packages/core/src/permission.ts`, `packages/core/src/session/execution.ts`, `packages/core/src/session/run-coordinator.ts`, `packages/core/src/session/diff.ts`, `packages/core/src/account/sql.ts`
- **Client:** `packages/client/src/promise/generated/client.ts`, `packages/client/src/solid/connection.ts`, `packages/client/src/shared-events.ts`, `packages/client/test/import-boundaries.test.ts`
- **CLI:** `packages/cli/src/server-process.ts`, `packages/cli/src/services/service-registration.ts`, `packages/cli/src/commands/commands.ts`, `packages/cli/script/build.ts`
- **External:** Claude Code Remote Control — `https://code.claude.com/docs/en/remote-control`, `https://code.claude.com/docs/en/changelog`, `https://code.claude.com/docs/en/security`, `https://code.claude.com/docs/en/data-usage`
- **External:** Expo SDK 57 — `https://docs.expo.dev/versions/latest/`, `https://docs.expo.dev/versions/latest/sdk/notifications.md`, `https://docs.expo.dev/versions/latest/sdk/securestore.md`, `https://docs.expo.dev/versions/latest/sdk/expo.md`, `https://docs.expo.dev/router/introduction.md`, `https://expo.dev/changelog/sdk-57`
- **External:** React Native — `https://reactnative.dev/docs/appstate`, `https://reactnative.dev/docs/network`; Apple — `https://developer.apple.com/documentation/uikit/preparing-your-ui-to-run-in-the-background`; Android — `https://developer.android.com/training/monitoring-device-state/doze-standby`; RFC 8252 — `https://www.rfc-editor.org/rfc/rfc8252.txt`
- **External:** TanStack Query React Native — `https://tanstack.com/query/latest/docs/framework/react/react-native`
- **External:** Coolify — `https://coolify.io/docs/applications/builds/docker-compose` (compose apps, magic variables, paths), `https://coolify.io/docs/core/networking/domains`, `https://coolify.io/docs/core/networking/proxy/overview`, `https://coolify.io/docs/troubleshoot/applications/gateway-timeout` (the 60-second Traefik read timeout), `https://coolify.io/docs/applications/configuration/health-checks`, `https://coolify.io/docs/applications/configuration/environment-variables`, `https://coolify.io/docs/databases/backups`, `https://coolify.io/docs/databases/restore`, `https://coolify.io/docs/applications/deployments/rolling-updates` (Compose excluded), `https://coolify.io/docs/applications/deployments/rollbacks`, `https://coolify.io/docs/applications/configuration/general` (pre/post-deployment commands), `https://coolify.io/docs/core/infrastructure/scaling/multi-server-deployments`, `https://coolify.io/docs/core/observability/log-drains/overview`
- **External (proxy upstreams):** `https://doc.traefik.io/traefik/expose/overview/` (WebSocket out of the box), `https://doc.traefik.io/traefik/reference/install-configuration/entrypoints/` (default timeouts)
