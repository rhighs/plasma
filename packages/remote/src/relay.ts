export * as RelayExecutor from "./relay.js"

import { Supercode } from "@supercode/client"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { Effect } from "effect"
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
    ? ({ t: "res", id: frame.id, ok: true, data: payload.data } as RemoteFrame.Response)
    : ({
        t: "res",
        id: frame.id,
        ok: false,
        error: { code: payload.code ?? "local_error", ...(payload.message === undefined ? {} : { message: payload.message }) },
      } as RemoteFrame.Response)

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
 * actually ran.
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
        if (sessionID === undefined) return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        return yield* call(() => client.session.get({ sessionID }))
      }
      case "session.interrupt": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined) return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
        return yield* call(() => client.session.interrupt({ sessionID }))
      }
      case "session.prompt": {
        const sessionID = requireString(frame, "sessionID")
        if (sessionID === undefined) return result(frame, false, { code: "invalid_request", message: "sessionID is required" })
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

        const replayed = yield* options.log
          .claim({ idem: id, method: frame.method, sessionID })
          .pipe(Effect.map((claim) => claim as { readonly fresh: boolean; readonly entry: { readonly result?: string } }))
        if (!replayed.fresh)
          return result(frame, true, {
            data: replayed.entry.result === undefined ? null : (JSON.parse(replayed.entry.result) as unknown),
          })

        const answered = yield* call(send)
        if (answered.ok) yield* options.log.complete(id, JSON.stringify(answered.data ?? null))
        else yield* options.log.abandon(id)
        return answered
      }
      default:
        return result(frame, false, {
          code: "unsupported",
          message: `${frame.method} is not served by this connector yet`,
        })
    }
  })

/** Binds the executor to one local server. */
export const make = (options: {
  readonly baseUrl: string
  readonly headers?: Record<string, string>
  readonly log?: CommandLog.Interface
}) => {
  const client = Supercode.make({ baseUrl: options.baseUrl, headers: options.headers }) as unknown as LocalCalls
  return { handle: (frame: RemoteFrame.Request) => execute(client, frame, { log: options.log }) }
}
