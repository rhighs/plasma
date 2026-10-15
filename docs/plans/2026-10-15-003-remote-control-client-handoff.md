---
title: Remote Control — Client Handoff (U7–U14, U16, U19)
type: handoff
status: active
date: 2026-10-15
---

# Remote Control — Client Handoff

This document hands the remaining remote-control units to whoever builds the two
client applications. Its source of truth is
`docs/plans/2026-10-13-002-feat-remote-control-plan.md` — read it first, including
"Audit corrections that shaped the design", which is binding. This document only
adds what the plan could not know: what is now built, where each remaining unit
plugs in, what this run learned, and what cannot be verified without equipment
this environment does not have.

Branch `remote-control-plane`. This document was authored while the work it
describes was still uncommitted; that work has since landed as `4e8a1c7c41`,
`0308e2887c` and the commit carrying this file, on top of `5beb63f714`. Read the
sections below as a description of the tree, not of the working state, and take
the commit list from `git log` rather than from here. The units that remain are
U7, U8, U9, U10, U11, U12, U13, U14, U16 and U19.

## Why these units were not built here

The remaining units are two client applications and their surfaces — U7 through
U14 and U16 are the web app, the mobile app, and the screens, transports and
flows on top of them — and this environment cannot verify them. No app package
exists (`packages/remote-app` and `packages/remote-ui` are absent). No Expo,
React Native or TanStack Query dependency appears in any manifest, lockfile
entry or installed tree — the only `react` in `bun.lock` is an optional,
uninstalled peer of an upstream TUI dependency. No built web output exists
anywhere, and the only Expo on the machine is a globally installed CLI under
mise's Node 22, not a project dependency.
There is no EAS CLI, no Xcode beyond the Command Line Tools (`xcrun simctl` is
unavailable), no Android SDK or adb, and therefore no simulator, no device and
no push registration. The workspace install covers the packages that exist; the
app toolchain is not in the lockfile at all, so building it is the first step of
the work rather than a detail of it.

That is the honest reason these units were deferred: they cannot be finished and
verified here, and this repository's rule is that every touched package's tests
run and the tree is left green. Some *machine-side* parts of U9, U10, U11, U12
and U13 (connector cases, the live event pump) are writable and testable here;
the units as specified are verified by a browser, a device and, for U19, a
deployed host. Do not read the deferral as a sequencing choice.

## What is done and verified

Ten commits carry the control plane, the connector and the client foundation.
The tip is `5beb63f714`; the remaining units build on this state.

| Commit | Unit | What landed |
| --- | --- | --- |
| `0fd5085bef` | U1 | `feat(schema,protocol): add the remote control-plane contract` — the remote schemas and the narrow `"remote"` HttpApi |
| `c8792a84d7` | U1–U3 | `feat(control,remote): control-plane service, accounts and the pairing ceremony` |
| `164d96b36d` | U3 | `feat(cli): add supercode remote pair, status and unpair` |
| `aacfc99069` | U3 | `feat(control): machine link with nonce-signed upgrade, heartbeat and revocation` |
| `211250f1a5` | U4 | `feat(remote): machine link client that dials out, publishes and survives` |
| `c4b25802bf` | U5 | `feat(control): serve the machine index over HTTP` |
| `8a1164693c` | U5 | `feat(control): client socket, relay allowlist and socket tickets` |
| `64cfdb3d0c` | U5 | `fix(control): make the client relay work, and stop one bad frame killing a socket` |
| `36dfacdb38` | U4 | `feat(remote): local-server snapshot adapter and the command log` |
| `5beb63f714` | U4 | `feat(remote,cli): serve relayed methods locally, and supercode remote connect` |

In plain terms: **the control plane** (`packages/control`) serves account
registration/login/refresh/logout and per-device login sessions; **pairing**
generates an Ed25519 key on the machine, runs the device-code ceremony, and
registers only the public half — the private key never leaves the machine, and
socket authentication is a signature over a single-use server-issued nonce;
**the machine link** dials out, heartbeats, and stops — rather than retries —
when revoked; **the read API** serves `machine.list`, `machine.get`,
`machine.workspace.list` and `machine.session.list` from an index that is
explicitly a cache, with a revision; **the client socket** authenticates with
single-use tickets, carries machine and session subscriptions with replay
anchors, and is built to fan out presence and machine events; and **the relay**
enforces an explicit method allowlist (`packages/control/src/relay.ts`) so that
only the seventeen named methods can ever reach a user's machine. On the
machine side, the **connector** (`packages/remote`, driven by
`supercode remote connect`) publishes a **snapshot** of workspaces and sessions
through the local server's own API (`LocalServer.read`), records command
outcomes in a **command log** with `pending | done | unknown` fates, and serves
allowlisted requests through **the relay executor**
(`RelayExecutor.execute` in `packages/remote/src/relay.ts`).

The working tree, uncommitted, adds:

- **U6, the shared client layer** — `packages/remote-client`: `Http.make`
  (typed control-plane client over the shared contract), `Connection.open`
  (reconnect semantics, status vocabulary, idle watchdog, foreground
  threshold), `Lifecycle.Adapter` (the platform seam), and `AnchorStore`
  (message anchors with injected persistence). Its tests include a bundling
  test that asserts the package reaches no Expo, DOM, Node or Bun runtime.
- **U15, replay and gaps** — `packages/control/src/replay.ts` plus
  `test/replay-gaps.test.ts` and `packages/remote/test/gap-resync.test.ts`:
  forward windows from an anchor, at-most-once application of live frames by
  `event_seq`, three distinguishable resync reasons, and bounded client
  queues that announce their hole instead of growing.
- **U17, hardening** — `packages/control/src/audit/` (no payload column by
  type), `src/security/log.ts` (field allowlist), `src/security/content.ts`
  (which methods a `metadata_only` machine refuses), migration
  `0003_machine_metadata_only`, Postgres-backed fixed-window rate-limit
  buckets, and the tenancy matrix that probes every relayed method from
  another account.
- **U18, deployment files** — `deploy/coolify/docker-compose.yaml` (with the
  `web` service left as a commented, marked placeholder), `Dockerfile.control`,
  `packages/control/script/migrate.ts`, the migration lock test, and
  `docs/deployment.md` with the release gates, backup/restore drill and an
  empty verification record.
- **The connector outbox** — `packages/remote/src/outbox.ts`, a bounded,
  file-backed buffer whose drops are reported as `queue_overflow` resyncs
  rather than silently skipped, wired in
  `packages/cli/src/commands/handlers/remote/connect.ts`.

**Evidence.** With the test database running: `packages/control` — 124 tests
across 10 files pass; `packages/remote` — 40 tests across 6 files;
`packages/remote-client` — 17 tests across 4 files; `packages/schema`'s
`test/remote-machine.test.ts` passes; and
`CONTROL_TEST_DATABASE_URL=… bun script/smoke.ts` in `packages/control` passes
end to end, exercising the real pairing ceremony, the machine link, the index
over HTTP, the client socket and its ticket, an allowlisted relay, an allowlist
refusal, a replay window from an anchor, an explicit resync for an unservable
anchor, and revocation closing the connector and every client stream.
`bun run check` from the repository root is green (22/22 tasks). One fixture in
`packages/remote-client/test/http.test.ts` was missing the new `metadata_only`
field; it is corrected in the working tree so the suites are green.

**What "verified" does not mean.** Nothing has run on a Coolify host. Every row
of the verification record at the end of `docs/deployment.md` reads "not yet
checked", and the restore drill table reads "not yet performed". No application
has been built or run. And, below, the live event stream has no producer yet,
so no client can watch a session move — only read one.

## The units that remain

Dependency order from the plan is unchanged: U7 and U8 first, then U9, then
U10/U12/U13/U14 in any order, then U16, then U19. Everything identity-,
connectivity- and replay-shaped they depend on is present. Two gaps cross-cut
the units and are described in "What this run learned": the machine has no live
event pump, and the client has no request/response correlator. Build those once,
early.

### U7 — Web app: login, pairing and browsing

The web app is sign-in, pairing approval, and browsing machines, workspaces and
sessions with honest offline and error states — an Expo Router project exporting
a static web build, with screens written once in a shared `packages/remote-ui`
against React Native primitives.

What exists: the whole HTTP surface the app opens with — `account.*`,
`pairing.preview` / `pairing.approve`, `machine.list` / `machine.get` /
`machine.workspace.list` / `machine.session.list`, `client.ticket` — wrapped in
`Http.make` in `packages/remote-client/src/http.ts`, with `Http.Options` already
carrying both the native bearer-token path and the web cookie path
(`credentials: "include"`). Machine status (`online | offline | revoked`, with
last-seen) is on the record and arrives live as `RemoteFrame.Presence`. The
client socket with reconnect semantics is `Connection.open` in
`packages/remote-client/src/connection.ts`; the lifecycle seam it consumes is
`Lifecycle.Adapter` in `packages/remote-client/src/lifecycle.ts`, whose web
implementation is `visibilitychange`; anchors persist through
`AnchorStore.Storage` (localStorage on web).

The seam, concretely: `packages/remote-app` (routes/layouts) and
`packages/remote-ui` (screens) are new; nothing exists to modify. The web export
plugs into the marked placeholder in `deploy/coolify/docker-compose.yaml`, which
already names `deploy/coolify/Dockerfile.web` — a file U7 must create.

Done means the plan's verification: the web build loads over HTTPS from a local
control plane and completes login and browsing with no console errors; and its
scenarios — two paired machines listed, an empty state that explains the pairing
command, a machine offline for a week still showing its last-seen time, an
expired session returning to sign-in without losing the route, and an approved
pairing request making the machine appear without a manual refresh. All of that
is testable against a locally running control plane, which this repository can
produce today.

### U8 — Mobile app: login, secure storage, lifecycle and deep links

The mobile app is the installable iOS/Android client: Keychain/Keystore
credentials, `AppState`-driven connection lifecycle, and the deep-link routes
that U16 later wires notifications into. The plan's bar is a signed production
build installed from internal distribution, not a development build.

What exists: the parts of the foundation this unit was designed around. The
lifecycle seam `Lifecycle.Adapter` exists precisely so the app supplies
`AppState` without the shared layer touching a platform API; `AnchorStore.Storage`
takes any persistence, so AsyncStorage drops in; `Http.Options.token` is the
bearer path; `Connection` already closes on `background` and rebuilds on
`foreground`, including the idle-threshold rule for the half-open socket after
suspension. The plan fixed the deep-link route shapes (`machine/:machineID/session/:sessionID`
and the filtered approvals inbox) so U16 is wiring rather than restructuring,
but no route implementation exists.

The seam: implement `Lifecycle.Adapter` and `AnchorStore.Storage` in the app,
plus secure credential storage (`expo-secure-store`, tokens only — Expo documents
a practical ~2 KB value limit) and the Expo Router routes. `packages/remote-app`
carries `app.json`/`app.config.ts`, `eas.json` and the mobile lifecycle adapter.

Done means the plan's scenarios: force-quit and relaunch lands signed in with
the anchor store intact; backgrounding closes the socket and returning catches
up from the anchor; a Wi-Fi-to-cellular switch reconnects within the backoff
budget; revoked credentials surface a signed-out state rather than an infinite
retry; and both deep links open the right screen from a cold start. The
transport half is testable without a device — `packages/remote-client/test/connection.test.ts`
already drives the fake-socket pattern for exactly these cases — but the
verification the plan names needs hardware: a signed build on a physical iOS
and Android device.

### U9 — Session start, prompt and live transcript

The core loop: pick a workspace, start or continue a session, send a prompt,
watch the transcript stream.

What exists and is verified: the relayed-request path end to end, proven by the
smoke run — a client socket `req` is ownership-checked, allowlist-checked,
forwarded to the machine's link, answered by `RelayExecutor.execute`, and
returned to the client. `session.prompt` is served with the client message id as
the idempotency key, and `session.messages` is served both as a plain page and
as the anchor-forward window the replay path uses. The control plane's replay
(`packages/control/src/replay.ts`) turns a subscription's anchor into a
`replay.window` event. Anchors live in `AnchorStore`.

What is missing, and where it plugs in:

- **The machine side of `session.create`.** The executor in
  `packages/remote/src/relay.ts` serves seven of the seventeen allowlisted
  methods; the rest return `unsupported` by design. Add a `session.create`
  case and widen the `LocalCalls` interface. The local endpoint takes
  `location: { directory }` (`Location.PublicRef`), and the client sends the
  opaque `workspace_id`, so the executor resolves workspace id → directory;
  `packages/remote/src/local-server.ts` already names that correspondence in
  `sessionsFrom`/`directoryIndex`.
- **The client-side request correlator.** `RemoteFrame.FromClient` has `req`
  and `res`, but `remote-client` has no module that mints a request id,
  remembers the deferred, and matches the response. Note the convention: a
  `req` carries no top-level machine id — the control plane reads
  `frame.params["machine_id"]` and strips it before relaying
  (`packages/control/src/server.ts`). Build this once; every client unit uses
  it.
- **The live half.** Nothing yet publishes machine `evt` frames — see "What
  this run learned". Until the pump exists, "watch the transcript stream"
  cannot be demonstrated.

Done means the plan's scenarios and verification: the same prompt sent twice
with one message id yields one durable inbox item and one message; a prompt sent
while the session is busy queues visibly instead of failing; a machine that goes
offline mid-prompt shows `unknown` and reconciles on reconnect; and a session
started from web is immediately continuable from mobile. The machine-side halves
are testable here — `packages/remote/test/relay.test.ts` and the control suite
already cover idempotency and cursor semantics — and the client half with the
fake-socket pattern.

### U10 — Live activity: tools, subagents, workflows

Tool calls with collapsible output, subagent and workflow rows, and status
transitions, using the orchestration surface that already exists.

What exists: `RemoteFrame.Event` carries a machine event with an optional
`event_seq`, and the control plane already uses that sequence as its gap
detector, refetching across a hole rather than merging (`replay.ts`).
`session.active` is served by the executor today; `task.list` and `workflow.list`
are in the allowlist with endpoint ids verified in
`packages/protocol/src/groups/orchestration.ts`, but the executor does not serve
them yet.

The seams: the event pump (a new module in `packages/remote`, wired in
`packages/cli/src/commands/handlers/remote/connect.ts` next to
`handlers.onRequest`, with `Outbox` as its disconnected buffer); executor cases
for `task.list` and `workflow.list`; and `packages/remote-ui/src/activity/*` for
the rendering.

Done means the plan's scenarios: a turn with three tool calls renders three rows
with status and duration; a subagent still running after the parent turn stays
visible as running; a workflow renders phase grouping and per-task state; a
failed row shows the failure state and not a spinner; and killing the socket
mid-turn freezes rows under a disconnected banner rather than marking work
failed. The control-plane half is already tested; the pump is testable here; the
rendering is not.

### U11 — Stop, interrupt and queued input

Stopping running work and seeing or cancelling queued input, with the
distinction between "stopped" and "nothing was running" visible.

What exists: `session.interrupt` is served by the executor, and the local
endpoint already returns `interrupted: false` for an idle no-op, so retry needs
no new protocol. `session.inbox.list` and `session.inbox.cancel` are allowlisted
with endpoint ids verified in `packages/protocol/src/groups/session.ts`, but the
executor does not serve them.

The seam: two more cases in `execute` and the matching `LocalCalls` entries in
`packages/remote/src/relay.ts`; the controls themselves in
`packages/remote-ui/src/session/controls.tsx`. The race rule is already
written down: the machine's answer is authoritative, and the client re-reads
session state after any interrupt instead of trusting its optimistic view.

Done means the plan's scenarios: stop a running turn and the transcript reflects
the interrupt; stop an idle session and the client says nothing was running;
two clients stopping at once both get a consistent result; a stop during an
approval wait releases the execution claim; and a queued prompt behind the
interrupted turn remains queued and can be cancelled individually.
The plan names `packages/control/test/interrupt-race.test.ts` for the
machine-side half.

### U12 — Approvals

A cross-machine approval inbox, the answer flow, and reconciliation with the
machine's authoritative pending state.

What exists: `session.permission.list` and `session.permission.reply` are in the
allowlist with ids verified in `packages/protocol/src/groups/permission.ts`, and
the reply field is `decision`. The machine is the arbiter — the first `reply`
wins, a rejection cascades to the session's other pending requests — and the
plan's audit correction is in force: **in this fork, `ask` can only be produced
by a plugin `permission.evaluate` hook**, so U12 also includes shipping a
reference hook and a deployment check that the path is exercisable. Without one
the inbox is permanently empty and U19 cannot pass.

The seams: executor cases for both permission methods; the reference hook and
its documentation in the connector package; and
`packages/remote-ui/src/approvals/*`. Staleness is a first-class case: pending
requests are process-local and do not survive a machine restart, so on reconnect
the client re-reads the list and anything no longer listed becomes
no-longer-pending and unanswerable.

Done means the plan's scenarios: a pending approval answered `once` lets the
turn continue; two simultaneous answers produce one winner and a stable
already-resolved code for the loser, with both clients converging; a request
cleared by a restart cannot be answered; rejecting one of three clears all
three in the client; `always` is offered only when the request carries a `save`
set; and a deployment without a hook reports "no approvals configured" rather
than looking broken. The concurrency and reconcile tests are named in the plan
as `packages/control/test/approval-concurrency.test.ts` and
`approval-reconcile.test.ts`.

### U13 — Diff review

Per-file change review for a turn range on both clients, without downloading the
repository: add/remove counts and hunks per file, unified on mobile and split on
wide screens.

What exists: `session.diff` is in the allowlist (endpoint id verified in
`packages/protocol/src/groups/session.ts`), is content-bearing — so
`metadata_only` machines refuse it with a policy code — and its semantics are
already precise: turn-based ranges, working-copy comparison for a step still
running, and rejection of ranges spanning a location change. Pure patch helpers
worth lifting rather than reimplementing live in `packages/tui/src/util/diff.ts`.
The connector does not serve the method yet; `packages/remote/test/relay.test.ts`
asserts that refusal today, which is the exact assertion to invert when the case
lands.

The seams: an executor case in `packages/remote/src/relay.ts` (plus widening
`LocalCalls`) and `packages/remote-ui/src/diff/*`.

Done means the plan's scenarios: three changed files render three entries with
correct counts and hunks; a turn with no changes renders an explicit empty
state; a large diff paginates per file without blocking the transcript; the
active session's diff is labelled as compared against the working copy; and a
range spanning a location change surfaces the machine's rejection as an
explanation. The pane must state which turn range it shows, because the
endpoint's range semantics are turn-based and not obvious.

### U14 — Multi-client presence and client switching

Two clients on one session both stay correct, and a client can take over the
view without disturbing work.

What exists: machine presence (`online | offline | revoked`) is published to
subscribers by `ClientSocket.presence` and flows to every subscribed client; the
control plane's two-client convergence is already tested in
`packages/control/test/replay-gaps.test.ts` ("two clients on one session
converge across duplicates, a hole and live frames"); and prompt serialization
is already handled by core's durable inbox admission, so this unit must not add
a second locking mechanism.

What is missing: *client* presence — the plan's "also open on iPhone" indicator.
There is no frame or read for viewers, and `ClientSocket.Interface.watchers`
(`packages/control/src/client-socket.ts`) is a replay primitive that exposes
socket objects, not something a UI can render. The plan names
`packages/control/src/relay/presence.ts` but no wire shape, so this unit has one
open design decision: a new frame or an HTTP read.

Done means the plan's scenarios: two clients viewing one session see the same
ordered events; two prompts within the same second are both admitted in order;
a client taking over after being offline adopts the newest anchor and shows no
duplicates; and a client whose anchor was invalidated by a committed revert
resyncs instead of rendering a partial transcript. Verification: no sequence of
concurrent client actions produces a divergent transcript.

### U16 — Push notifications

Approvals and completion reaching a backgrounded phone, carrying no content,
opening the right session, and not disturbing a session the user is already
reading.

What exists: nothing of U16 itself. No `push_registration` table exists (the
migrations stop at `0003_machine_metadata_only`), no push module, no protocol
group, no provider integration. Its inputs from other units are partly there:
completion is derivable from `Session.Info.outcome` in the index snapshot, and
approval signals are the events U12 will produce.

The seams, all new: a migration for `push_registration` (per `login_session`, so
revoking a device stops its notifications); `packages/control/src/push/*` with
the Expo push transport for the first release; a protocol group for device
registration; and `packages/remote-app/src/notifications/*` for tap handling on
the route shapes U8 fixes. Suppression depends on U14, so U14 must land first.
The payload rule is non-negotiable and cheap to test: the notification carries
`{machine_id, session_id, kind}` and nothing else — no prompt text, no tool
output, no file path, no session title.

Done means the plan's scenarios: an approval raised while the phone is
backgrounded notifies and the tap opens that session; a device viewing the
session is not notified; an invalid token disables the registration rather than
retrying forever; a provider outage leaves the in-app inbox working with no
user-visible error; revoking a login session stops its notifications on the next
send. The plan names `packages/control/test/push-payload.test.ts` as the
content-free proof.

### U19 — Cross-machine, cross-account acceptance

The end-to-end acceptance the brief specifies, run against a real Coolify
deployment: two machines paired to one account, a real coding task whose turn
runs, whose diff and test result are read from both clients, an approval answered
from mobile while the TUI shows it, both clients answering once at the same
moment, disconnecting mid-turn, redeploying the control plane, reconnecting with
no repeated command and no divergence, and a second account seeing none of it.

What exists: U18's files and the migration lock; `docs/deployment.md` with the
deployment procedure, the restore drill, the rollback procedure and the
verification record; and the smoke script, which is the closest evidence today —
`packages/control/script/smoke.ts` runs the real control plane and connector
through pairing, the link, the index, the client socket, allowlisting, a replay
window, a resync and revocation in one process, and it passes. It is not the
acceptance: the machine is stubbed, there is no coding turn, no deployment and
no second device.

What is missing: a Coolify host on which the deployment has actually been
performed; the web and signed mobile builds; U12 for the approval legs; U16 for
the notification legs; and a real repository with a test command on each of two
machines. Every **[verify]** row in `docs/deployment.md` is "not yet checked"
and the restore drill is "not yet performed" — that table is the acceptance's
first working surface.

Done means the acceptance record in `docs/deployment.md` shows every scenario
with its observed result, date and revision; the scripted parts belong under
`packages/control/test/acceptance/`, and the mobile and push legs are manual
because the platform requires real devices. The mobile leg must be the signed
production build installed from internal distribution, not a development build.
Failure modes are recorded, not just passes — particularly the `unknown` outcome
from the command log and the `resync_required` reasons from U15.

## The one decision that most affects the two apps

The plan chooses **one universal Expo app** (A4, D9) that produces the web build
and both native builds, with a platform-neutral shared layer
(`packages/remote-client`) and a shared component layer written against React
Native primitives (`packages/remote-ui`). The tradeoff is explicit: one codebase
ships all three targets in a first release that must have both a web app and an
installable mobile app, at the cost of react-native-web compromises on the web
surface and a dependency on Expo's web output for authenticated dynamic routes.
The plan rates that dependency its top client risk and requires an explicit
spike at the start of U7 before screens are built on it.

The escape hatch is equally explicit: a **Vite + React web shell replacing only
the outermost layer**. Because `packages/remote-client` has no Expo or DOM
dependency — enforced by its bundling test — swapping the shell does not touch
the transport, the query layer or the anchor store. What would trigger it: the
U7 spike showing Expo Router's web output cannot serve the app's authenticated
dynamic routes, or the web experience needing DOM-only components beyond the
outermost layout (the desktop two-pane transcript and diff experience is the
plausible pressure point). If either happens, reach for the shell rather than
fighting the web build. Two conditions keep the swap cheap and are worth
protecting: `packages/remote-ui` must stay on React Native primitives, and
platform-specific files must stay in the app package's outermost layout. Neither
is mechanically enforced today; the import-boundary test covers only
`remote-client`.

## What verifying the deferred work requires

- **Dependencies.** Add Expo, React, React Native and TanStack Query to the root
  catalog and the app packages, then run `bun install` against a registry. None
  of them is declared or installed now, and `bun.lock` has no entry for any of
  them; this is a prerequisite with a network dependency, not a formality.
- **The Expo toolchain.** Development builds go through EAS — Expo Go cannot
  deliver the required native behaviour, and Android push is unavailable in Expo
  Go — so an Expo account and the EAS CLI. A local native build needs either
  Xcode with a simulator runtime or the Android SDK with adb, neither of which
  is present here. The `expo` binary on PATH in this environment is a globally
  installed CLI under mise's Node 22; do not mistake it for readiness.
- **A device or simulator.** U8's bar is a signed production build on a physical
  iOS and Android device; the lifecycle and deep-link behaviours it verifies are
  device behaviours. U19's mobile leg uses that same signed artifact.
- **A Coolify host for U19**, plus the deployment itself, two machines with real
  repositories, and a second account. U16 additionally needs FCM/APNs
  credentials and a push-capable build.

## What this run learned that changes the deferred work

**The live path has no producer yet.** `supercode remote connect` wires
`snapshot` and `handlers.onRequest` and nothing else
(`packages/cli/src/commands/handlers/remote/connect.ts`); nothing subscribes to
the local `GET /api/event` stream and publishes `evt` frames. The outbox exists
to buffer exactly those frames, and the control plane's gap detection keys on
`RemoteFrame.Event.event_seq`, so the pump must stamp it. This is the first
machine-side piece U10 needs, and U9's streaming transcript inherits it.

**The executor serves 7 of the 17 allowlisted methods.** `session.list`,
`session.get`, `session.active`, `session.prompt`, `session.messages`,
`session.interrupt` and `project.list` are implemented; `session.create`,
`session.diff`, the inbox and permission methods, `location.get`,
`worktree.list`, `task.list` and `workflow.list` return `unsupported` by design.
So most of the machine side of U9, U11, U12 and U13 is "add a case and widen
`LocalCalls`" in `packages/remote/src/relay.ts`, and the allowlist plus the
endpoint ids are already verified.

**`machine_id` travels inside `params` on a relayed request.** The plan's frame
sketch shows it at the top level of `req`; the implemented schema has the
control plane read `frame.params["machine_id"]` and strip it before relaying.
The client correlator U9 builds should own that convention, or every client
feature re-discovers it.

**`metadata_only` has no writer.** The column, migration, relay enforcement,
content-policy list and the read-model field all exist, but no endpoint sets it
— only a test helper writes SQL directly. The machine-detail screen in U7/U8
needs that endpoint, and U19's policy scenario needs it too. Adding it is
control-plane work with an audit action, not client work.

**Rate limits stop short of the relay.** The buckets cover login, registration,
pairing start/poll and challenge only; the plan's U17 also asked for socket
connections and relayed requests. If those are wanted before U19, they belong to
a follow-up on the control plane rather than to a client unit.

**Replay vocabulary the client must implement, exactly.** Subscribe with
`anchor`; answer with an `evt` whose `event.type` is `replay.window` (the one
event shape the control plane reserves, `{messages, anchor}`); apply messages by
identity and discard anything the refetched window already covers; treat the
three `resync_required` reasons (`anchor_unavailable`, `queue_overflow`,
`machine_restarted`) as distinct; and treat the client's own anchor as
authoritative. `packages/remote-client/src/anchor-store.ts` and the comment on
`Event` in `packages/schema/src/remote-frame.ts` are the reference.

**Do not build a second cursor format.** The anchor a client holds is a message
id, and the only translation to the server's cursor happens in one place,
`cursorAfter` in `packages/remote/src/relay.ts`. Reuse it.

**The web slot is already cut.** The Compose file carries a commented `web`
service that names `deploy/coolify/Dockerfile.web`; U7 must create that
Dockerfile and uncomment the service as part of its deliverable.

**Platform neutrality is proven for the browser only.** The bundling test in
`packages/remote-client/test/import-boundaries.test.ts` bundles with
`--target=browser`; the React Native leg the plan names cannot run here, and it
is a Metro question rather than a `bun build` one. U8 should add a Metro-side
check (or an explicit, reasoned equivalent) instead of assuming the browser test
covers the native entry.

**The smoke script is the fixture to grow, not to replace.** It already boots
the real control plane and drives the real connector through pairing, the link,
the index, the client socket, allowlisting, replay and revocation in one process,
and it is what makes the machine-side halves of the remaining units testable
here. Extending it with a stub machine that streams events is the cheapest way
to exercise U9/U10 server-side before a deployment exists. U19 remains the only
place the real deployment, the real devices and the real apps are exercised
together.

## Suggested order

The machine-side gaps are cheaply testable here and unblock everything else:
build the event pump, the missing executor cases, the client request correlator
and the `metadata_only` setter first, extending the smoke script as they land.
Then run the U7 spike — the web output mode decision — and build the two app
shells against the already-working HTTP surface. Only then do the session
surfaces, which depend on all of the above.
