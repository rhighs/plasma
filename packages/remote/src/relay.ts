export * as RelayExecutor from "./relay.js"

import { Supercode } from "@supercode/client"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { Effect, Result } from "effect"
import { CommandLog } from "./command-log.js"

/**
 * Serves a relayed request by calling the local server.
 *
 * The connector holds no policy of its own: every method here lands on the same
 * endpoint the TUI would call, under the same permission evaluation. That is
 * what keeps local authority real — the relay adds reach, not power.
 *
 * Only the methods this file actually implements are served. Anything else is
 * refused as `unsupported` rather than guessed at, so an unimplemented method
 * is a visible gap instead of a wrong call.
 */
export interface LocalCalls {
  readonly session: {
    readonly list: (input?: unknown) => Promise<unknown>
    readonly get: (input: { readonly sessionID: string }) => Promise<unknown>
    readonly active: () => Promise<unknown>
    readonly interrupt: (input: { readonly sessionID: string }) => Promise<unknown>
    readonly prompt: (input: unknown) => Promise<unknown>
    readonly messages: (input: {
      readonly sessionID: string
      readonly limit?: number
      readonly order?: "asc" | "desc"
      readonly cursor?: string
      readonly type?: string
    }) => Promise<unknown>
    readonly diff: (input: {
      readonly sessionID: string
      readonly from?: string
      readonly to?: string
      readonly context?: number
    }) => Promise<unknown>
  }
  readonly permission: {
    readonly list: (input: { readonly sessionID: string }) => Promise<unknown>
    readonly reply: (input: {
      readonly sessionID: string
      readonly requestID: string
      readonly decision: "once" | "always" | "reject"
      readonly message?: string
    }) => Promise<unknown>
  }
  readonly project: {
    readonly list: () => Promise<unknown>
  }
}

export interface Options {
  readonly log?: CommandLog.Interface
}

const result = (
  frame: RemoteFrame.Request,
  ok: boolean,
  payload: { readonly data?: unknown; readonly code?: string; readonly message?: string },
): RemoteFrame.Response =>
  ok
    ? // `data` is normalised to null rather than omitted: the frame schema
      // requires the field, and a void method's answer would otherwise fail to
      // decode at the control plane and be dropped as if it had never arrived.
      ({ t: "res", id: frame.id, ok: true, data: payload.data ?? null } satisfies RemoteFrame.Response)
    : ({
        t: "res",
        id: frame.id,
        ok: false,
        error: {
          code: payload.code ?? "local_error",
          ...(payload.message === undefined ? {} : { message: payload.message }),
        },
      } satisfies RemoteFrame.Response)

const requireString = (frame: RemoteFrame.Request, key: string) => {
  const value = frame.params[key]
  return typeof value === "string" ? value : undefined
}

/**
 * Maps one relayed request onto a local call and answers it.
 *
 * `id` on a prompt is the idempotency key: core already reconciles a reused
 * inbox item id whether the item is pending or already delivered, so a retried
 * prompt cannot admit a second one even without the log. The log covers the
 * gap the log is for — knowing whether a command whose outcome we never saw
 * actually ran — which is also why a permission reply, a command that can only
 * settle once, goes through it when the frame carries an idempotency key.
 */
export const execute = (
  client: LocalCalls,
  frame: RemoteFrame.Request,
  options: Options = {},
): Effect.Effect<RemoteFrame.Response> =>
  Effect.gen(function* () {
    const call = <A>(run: () => Promise<A>) =>
      Effect.tryPromise({ try: run, catch: (cause) => cause }).pipe(
        Effect.map((data) => result(frame, true, { data })),
        Effect.catch((cause) =>
          Effect.succeed(
            result(frame, false, {
              code: "local_error",
              message: cause instanceof Error ? cause.message : "the local server refused",
            }),
          ),
        ),
      )

    switch (frame.method) {
      case "session.list":
        return yield* call(() => client.session.list(frame.params))
      case "session.active":
        return yield* call(() => client.session.active())
      case "project.list":
        return yield* call(() => client.project.list())
      case "session.get": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        return yield* call(() => client.session.get({ sessionID }))
      }
      case "session.messages": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        const anchor = requireString(frame, "anchor")
        // Without an anchor this is the plain paginated read, relayed as given.
        if (anchor === undefined) return yield* call(() => client.session.messages({ sessionID, ...readParams(frame) }))
        return yield* forwardWindow(client, frame, sessionID, anchor)
      }
      case "session.diff": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        const range = diffRange(frame)
        if (range === undefined)
          return result(frame, false, {
            code: "invalid_request",
            message: "from and to must be message ids, and context a non-negative integer",
          })
        return yield* call(() => client.session.diff({ sessionID, ...range }))
      }
      case "session.permission.list": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        return yield* call(() => client.permission.list({ sessionID }))
      }
      case "session.permission.reply": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        const requestID = requireString(frame, "requestID")
        if (requestID === undefined)
          return result(frame, false, { code: "invalid_request", message: "requestID is required" })
        const decision = frame.params["decision"]
        if (decision !== "once" && decision !== "always" && decision !== "reject")
          return result(frame, false, {
            code: "invalid_request",
            message: "decision must be once, always or reject",
          })
        const message = frame.params["message"]
        if (message !== undefined && typeof message !== "string")
          return result(frame, false, { code: "invalid_request", message: "message must be a string" })
        const run = call(() =>
          client.permission.reply({
            sessionID,
            requestID,
            decision,
            ...(message === undefined ? {} : { message }),
          }),
        )
        // A reply settles a request exactly once — the local permission store
        // refuses a second answer — so a retry whose outcome was never seen has
        // to replay the recorded one instead of asking again.
        if (options.log === undefined || frame.idem === undefined) return yield* run
        return yield* logged(frame, options.log, { idem: frame.idem, sessionID }, run)
      }
      case "session.interrupt": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        return yield* call(() => client.session.interrupt({ sessionID }))
      }
      case "session.prompt": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined)
          return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        const id = requireString(frame, "id") ?? frame.idem
        const send = () =>
          client.session.prompt({
            sessionID,
            ...(id === undefined ? {} : { id }),
            ...(typeof frame.params["text"] === "string" ? { text: frame.params["text"] } : {}),
            ...(frame.params["delivery"] === "queue" || frame.params["delivery"] === "steer"
              ? { delivery: frame.params["delivery"] }
              : {}),
            ...(frame.params["resume"] === false ? { resume: false } : {}),
          })

        if (options.log === undefined || id === undefined) return yield* call(send)
        return yield* logged(frame, options.log, { idem: id, sessionID }, call(send))
      }
      default:
        return result(frame, false, {
          code: "unsupported",
          message: `${frame.method} is not served by this connector yet`,
        })
    }
  })

/**
 * The local server's continuation for "the page after this message".
 *
 * The server resolves the message id to a sequence position itself
 * (`SessionStore.messages`), so what the connector hands over is the same
 * opaque cursor the server would return as `cursor.next`, rebuilt from the one
 * field a remote client holds. This is the only place that format is touched,
 * and it is the server's format rather than a second one.
 */
export const cursorAfter = (messageID: string): string =>
  Buffer.from(JSON.stringify({ id: messageID, order: "asc", direction: "next" })).toString("base64url")

/** The plain read parameters a relayed `session.messages` passes through. */
const readParams = (
  frame: RemoteFrame.Request,
): {
  readonly limit?: number
  readonly order?: "asc" | "desc"
  readonly cursor?: string
  readonly type?: string
} => {
  const limit = frame.params["limit"]
  const order = frame.params["order"]
  const cursor = frame.params["cursor"]
  const type = frame.params["type"]
  return {
    ...(typeof limit === "number" ? { limit } : {}),
    ...(order === "asc" || order === "desc" ? { order } : {}),
    ...(typeof cursor === "string" ? { cursor } : {}),
    // The filter is the server's to validate; a dropped `type` would answer a
    // different question than the one asked, so only a string travels.
    ...(typeof type === "string" ? { type } : {}),
  }
}

/**
 * The turn range a relayed `session.diff` passes through, in the shape the
 * local endpoint declares: message ids for the boundaries and a non-negative
 * integer for the context width. A boundary of the wrong kind is refused
 * rather than dropped — a dropped `from` asks for a different range, not for
 * no range.
 */
const diffRange = (
  frame: RemoteFrame.Request,
): { readonly from?: string; readonly to?: string; readonly context?: number } | undefined => {
  const from = frame.params["from"]
  const to = frame.params["to"]
  const context = frame.params["context"]
  if (from !== undefined && typeof from !== "string") return undefined
  if (to !== undefined && typeof to !== "string") return undefined
  if (context !== undefined && (typeof context !== "number" || !Number.isInteger(context) || context < 0))
    return undefined
  return {
    ...(from === undefined ? {} : { from }),
    ...(to === undefined ? {} : { to }),
    ...(context === undefined ? {} : { context }),
  }
}

/**
 * Runs one command under the command log.
 *
 * A claim that is not fresh returns the recorded outcome instead of running
 * anything again; a call whose outcome was never observed is left `unknown`
 * for the caller to reconcile rather than recorded as a failure. The recorded
 * outcome is only an answer when it belongs to the same method: an idempotency
 * key reused across commands is a client defect, and replaying the other
 * command's outcome for it would be a lie.
 */
const logged = (
  frame: RemoteFrame.Request,
  log: CommandLog.Interface,
  input: { readonly idem: string; readonly sessionID: string },
  run: Effect.Effect<RemoteFrame.Response>,
): Effect.Effect<RemoteFrame.Response> =>
  Effect.gen(function* () {
    const claim = yield* log.claim({ idem: input.idem, method: frame.method, sessionID: input.sessionID })
    if (!claim.fresh) {
      if (claim.entry.method !== frame.method)
        return result(frame, false, {
          code: "invalid_request",
          message: `the idempotency key ${input.idem} was used for ${claim.entry.method}`,
        })
      return result(frame, true, {
        data: claim.entry.result === undefined ? null : JSON.parse(claim.entry.result),
      })
    }

    const answered = yield* run
    if (answered.ok) yield* log.complete(input.idem, JSON.stringify(answered.data ?? null))
    else yield* log.abandon(input.idem)
    return answered
  })

/**
 * Serves the messages after a client's anchor, oldest first.
 *
 * An anchor the server cannot resolve yields an empty page, which is also the
 * honest answer when the anchor is the newest message — so the head is read to
 * tell the two apart, and a missing anchor is reported as `anchor_unavailable`
 * rather than as an empty window a client would trust.
 */
const forwardWindow = (
  client: LocalCalls,
  frame: RemoteFrame.Request,
  sessionID: string,
  anchor: string,
): Effect.Effect<RemoteFrame.Response> =>
  Effect.gen(function* () {
    const limit = typeof frame.params["limit"] === "number" ? frame.params["limit"] : undefined
    const page = yield* Effect.result(
      Effect.tryPromise({
        try: () =>
          client.session.messages({
            sessionID,
            ...(limit === undefined ? {} : { limit }),
            cursor: cursorAfter(anchor),
          }),
        catch: (cause) => cause,
      }),
    )
    if (Result.isFailure(page)) return failure(frame, page.failure)

    const messages = messagesOf(page.success)
    if (messages === undefined)
      return result(frame, false, {
        code: "local_error",
        message: "the local server returned an unreadable message page",
      })
    if (messages.length > 0) {
      const id = idOf(messages[messages.length - 1])
      return result(frame, true, { data: { messages, ...(id === undefined ? {} : { anchor: id }) } })
    }

    const head = yield* Effect.result(
      Effect.tryPromise({
        try: () => client.session.messages({ sessionID, order: "desc", limit: 1 }),
        catch: (cause) => cause,
      }),
    )
    if (Result.isFailure(head)) return failure(frame, head.failure)
    const newest = messagesOf(head.success)?.[0]
    // Empty because the anchor is the head is a window with nothing in it;
    // empty because the anchor is gone is a window the client cannot trust.
    if (newest !== undefined && idOf(newest) === anchor) return result(frame, true, { data: { messages: [], anchor } })
    return result(frame, false, { code: "anchor_unavailable", message: "the anchor is no longer in this session" })
  })

const failure = (frame: RemoteFrame.Request, cause: unknown): RemoteFrame.Response => {
  const name = typeof cause === "object" && cause !== null && "name" in cause ? cause.name : undefined
  if (name === "SessionNotFoundError")
    return result(frame, false, { code: "session_not_found", message: "the session is gone from this machine" })
  return result(frame, false, {
    code: "local_error",
    message: cause instanceof Error ? cause.message : "the local server refused",
  })
}

const messagesOf = (page: unknown): ReadonlyArray<unknown> | undefined => {
  if (typeof page !== "object" || page === null) return undefined
  const data = "data" in page ? page.data : undefined
  return Array.isArray(data) ? data : undefined
}

const idOf = (message: unknown): string | undefined => {
  if (typeof message !== "object" || message === null) return undefined
  const id = "id" in message ? message.id : undefined
  return typeof id === "string" ? id : undefined
}

/** Binds the executor to one local server. */
export const make = (options: {
  readonly baseUrl: string
  readonly headers?: Record<string, string>
  readonly log?: CommandLog.Interface
}) => {
  const client = Supercode.make({ baseUrl: options.baseUrl, headers: options.headers }) as unknown as LocalCalls
  return { handle: (frame: RemoteFrame.Request) => execute(client, frame, { log: options.log }) }
}
