export * as RemoteFrame from "./remote-frame.js"

import { Schema } from "effect"
import { NonNegativeInt } from "./schema.js"

/**
 * The envelope the machine link speaks, in both directions.
 *
 * One vocabulary for two hops: the machine talks to the control plane with it
 * today, and clients will talk to the control plane with the same frames when
 * the relay lands. Keeping it one shape means the control plane routes rather
 * than translates.
 *
 * The socket is authenticated before the first frame (the upgrade carries a
 * signature over a server-issued nonce), so `hello` is a greeting, not a
 * credential exchange.
 */
export const Version = 1

export const ProtocolVersion = Schema.Int.check(Schema.isGreaterThanOrEqualTo(1))
export type ProtocolVersion = typeof ProtocolVersion.Type

const tagged = <const T extends string, F extends Schema.Struct.Fields>(t: T, fields: F) =>
  Schema.Struct({ t: Schema.Literal(t), ...fields }).annotate({ identifier: `RemoteFrame.${t}` })

/** The path a machine upgrades to. Query parameters carry the nonce and signature. */
export const machineSocketPath = "/api/remote/machine/connect"
export const nonceQuery = "nonce_id"
export const signatureQuery = "signature"

/** Close codes the machine can act on rather than guessing from a bare close. */
export const closeCodes = {
  /** The signature or nonce was rejected before the socket was admitted. */
  unauthorized: 4401,
  /** The machine was unpaired while connected. Do not reconnect. */
  revoked: 4403,
  /** Heartbeat went unanswered. Reconnect with a fresh nonce. */
  heartbeatTimeout: 4408,
  /** The server is shutting down. Reconnect with backoff. */
  goingAway: 1001,
} as const

export const Hello = tagged("hello", {
  v: ProtocolVersion,
  machine_id: Schema.String,
  /**
   * Identifies the process behind the connection. It changes when the
   * connector restarts, which is the one fact the control plane cannot infer
   * from a reconnect: a laptop that lost its network comes back with its
   * in-memory replay windows intact, a restarted connector does not. Optional
   * so a connector that predates this field is still admitted.
   */
  boot: Schema.optional(Schema.String),
}).annotate({ identifier: "RemoteFrame.Machine.Hello" })
export interface Hello extends Schema.Schema.Type<typeof Hello> {}

export const Welcome = tagged("welcome", {
  v: ProtocolVersion,
  heartbeat_ms: NonNegativeInt,
  server_time: Schema.Number,
  generation: NonNegativeInt,
}).annotate({ identifier: "RemoteFrame.Machine.Welcome" })
export interface Welcome extends Schema.Schema.Type<typeof Welcome> {}

export const Ping = tagged("ping", {}).annotate({ identifier: "RemoteFrame.Machine.Ping" })
export const Pong = tagged("pong", {}).annotate({ identifier: "RemoteFrame.Machine.Pong" })

export const Revoked = tagged("revoked", {
  reason: Schema.String,
}).annotate({ identifier: "RemoteFrame.Machine.Revoked" })
export interface Revoked extends Schema.Schema.Type<typeof Revoked> {}

/**
 * A workspace the machine can run a session in: a project root, one of its git
 * worktrees, or a plain directory a session has used. It is not the
 * repository's `Workspace` type, which is an unused provider-backed sandbox.
 */
export const Workspace = Schema.Struct({
  workspace_id: Schema.String,
  project_id: Schema.String,
  kind: Schema.Literals(["project", "worktree", "directory"]),
  name: Schema.String,
  directory: Schema.String,
  vcs: Schema.optional(Schema.String),
}).annotate({ identifier: "RemoteFrame.Workspace" })
export interface Workspace extends Schema.Schema.Type<typeof Workspace> {}

export const Session = Schema.Struct({
  session_id: Schema.String,
  workspace_id: Schema.optional(Schema.String),
  parent_id: Schema.optional(Schema.String),
  title: Schema.optional(Schema.String),
  outcome: Schema.optional(Schema.Literals(["succeeded", "failed", "interrupted"])),
  status: Schema.Literals(["running", "idle"]),
  last_activity_at: Schema.Number,
}).annotate({ identifier: "RemoteFrame.Session" })
export interface Session extends Schema.Schema.Type<typeof Session> {}

/**
 * Replace-all snapshots, not deltas. A machine that reconnects after a week
 * must not have to replay a week of index changes, and a snapshot is small
 * enough that resending is cheaper than reconciling.
 */
export const Snapshot = Schema.Union([
  tagged("snapshot", {
    kind: Schema.Literal("workspaces"),
    revision: NonNegativeInt,
    data: Schema.Array(Workspace),
  }),
  tagged("snapshot", {
    kind: Schema.Literal("sessions"),
    revision: NonNegativeInt,
    data: Schema.Array(Session),
  }),
]).annotate({ identifier: "RemoteFrame.Machine.Snapshot" })
export type Snapshot = typeof Snapshot.Type

/** Requests the control plane relays to the machine, and their replies. */
export const Request = tagged("req", {
  id: Schema.String,
  method: Schema.String,
  params: Schema.Record(Schema.String, Schema.Unknown),
  idem: Schema.optional(Schema.String),
}).annotate({ identifier: "RemoteFrame.Machine.Request" })
export interface Request extends Schema.Schema.Type<typeof Request> {}

export const Response = Schema.Union([
  tagged("res", { id: Schema.String, ok: Schema.Literal(true), data: Schema.Unknown }),
  tagged("res", {
    id: Schema.String,
    ok: Schema.Literal(false),
    error: Schema.Struct({ code: Schema.String, message: Schema.optional(Schema.String) }),
  }),
]).annotate({ identifier: "RemoteFrame.Machine.Response" })
export type Response = typeof Response.Type

export const Event = tagged("evt", {
  session_id: Schema.String,
  event_seq: Schema.optional(NonNegativeInt),
  ephemeral: Schema.optional(Schema.Boolean),
  /**
   * The machine's own event payload, opaque to the control plane.
   *
   * One shape is reserved for the control plane and never produced by the
   * machine: a replay window, `{ type: "replay.window", messages, anchor }`,
   * sent when the control plane answers a subscription's anchor with the
   * messages it missed. It travels as an `evt` frame so a window and live
   * events share one ordered channel and the client applies both by message
   * identity.
   */
  event: Schema.Unknown,
}).annotate({ identifier: "RemoteFrame.Machine.Event" })
export interface Event extends Schema.Schema.Type<typeof Event> {}

/**
 * A client's live window is no longer serviceable, in either direction.
 *
 * The machine sends it to the control plane when its own buffer for the link
 * dropped frames (`queue_overflow`); the control plane sends it to a client and
 * the reason says which kind of hole the client must refetch across:
 *
 * - `anchor_unavailable`  the machine cannot resolve the client's last message
 * - `queue_overflow`      frames were dropped from a full outbound queue
 * - `machine_restarted`   the connector restarted; its in-memory state is gone
 */
export const ResyncRequired = tagged("resync_required", {
  machine_id: Schema.optional(Schema.String),
  session_id: Schema.optional(Schema.String),
  reason: Schema.Literals(["anchor_unavailable", "queue_overflow", "machine_restarted"]),
}).annotate({ identifier: "RemoteFrame.Machine.ResyncRequired" })
export interface ResyncRequired extends Schema.Schema.Type<typeof ResyncRequired> {}

/**
 * A client subscribing to a machine's stream. A session-scoped subscription is
 * what a live transcript uses; a machine-scoped one is the session list.
 */
export const Subscribe = tagged("sub", {
  machine_id: Schema.String,
  session_id: Schema.optional(Schema.String),
  /** The last message the client holds, so the machine can refetch forward. */
  anchor: Schema.optional(Schema.String),
}).annotate({ identifier: "RemoteFrame.Client.Subscribe" })
export interface Subscribe extends Schema.Schema.Type<typeof Subscribe> {}

export const Unsubscribe = tagged("unsub", {
  machine_id: Schema.String,
  session_id: Schema.optional(Schema.String),
}).annotate({ identifier: "RemoteFrame.Client.Unsubscribe" })
export interface Unsubscribe extends Schema.Schema.Type<typeof Unsubscribe> {}

/** Machine connectivity, so a client can render "offline" without a request. */
export const Presence = tagged("presence", {
  machine_id: Schema.String,
  status: Schema.Literals(["online", "offline", "revoked"]),
}).annotate({ identifier: "RemoteFrame.Client.Presence" })
export interface Presence extends Schema.Schema.Type<typeof Presence> {}

/** Frames a machine sends. */
export const FromMachine = Schema.Union([Hello, Pong, Snapshot, Response, Event, ResyncRequired]).annotate({
  identifier: "RemoteFrame.FromMachine",
})
export type FromMachine = typeof FromMachine.Type

/** Frames the control plane sends to a machine. */
export const ToMachine = Schema.Union([Welcome, Ping, Revoked, Request, ResyncRequired]).annotate({
  identifier: "RemoteFrame.ToMachine",
})
export type ToMachine = typeof ToMachine.Type

/** Frames a client sends. */
export const FromClient = Schema.Union([Subscribe, Unsubscribe, Request, Pong]).annotate({
  identifier: "RemoteFrame.FromClient",
})
export type FromClient = typeof FromClient.Type

/** Frames the control plane sends to a client. */
export const ToClient = Schema.Union([Welcome, Ping, Response, Event, Presence, ResyncRequired]).annotate({
  identifier: "RemoteFrame.ToClient",
})
export type ToClient = typeof ToClient.Type

/** The path a client upgrades to. The ticket travels in the query, not a header. */
export const clientSocketPath = "/api/remote/client/connect"
export const ticketQuery = "ticket"
