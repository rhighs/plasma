export * as Relay from "./relay.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Context, Deferred, Effect, Layer, Schema } from "effect"
import { Machines } from "./machines.js"
import { ContentPolicy } from "./security/content.js"
import { MachineSocket } from "./socket.js"

/**
 * The explicit method allowlist.
 *
 * This is the primary control on what a remote client can reach. The local
 * server's API is shell-equivalent by its own documentation — `fs.write`,
 * `pty.connect`, `credential.*` and `debug.*` are all reachable through it —
 * so the relay forwards a named set and refuses everything else at the control
 * plane, before any frame reaches a user's machine. The machine refuses
 * unknown methods too; that is defence in depth, not the primary check.
 *
 * Every entry is a real endpoint id, and adding one is a security decision
 * rather than a convenience.
 */
export const allowedMethods: ReadonlySet<string> = new Set([
  "session.list",
  "session.get",
  "session.create",
  "session.prompt",
  "session.active",
  "session.messages",
  "session.interrupt",
  "session.diff",
  "session.inbox.list",
  "session.inbox.cancel",
  "session.permission.list",
  "session.permission.reply",
  "project.list",
  "location.get",
  "worktree.list",
  "task.list",
  "workflow.list",
])

export const relayErrorCodes = [
  "method_not_allowed",
  "metadata_only",
  "machine_offline",
  "timeout",
  "machine_gone",
] as const
export type RelayErrorCode = (typeof relayErrorCodes)[number]

export class RelayError extends Schema.TaggedError<RelayError>()("ControlRelayError", {
  code: Schema.Literals(relayErrorCodes),
  message: Schema.String,
}) {}

export interface Interface {
  readonly request: (input: {
    readonly machineID: string
    readonly method: string
    readonly params: Readonly<Record<string, unknown>>
    readonly idem?: string
  }) => Effect.Effect<RemoteFrame.Response, RelayError>
  /** Delivers a machine's reply to whoever is waiting for it. */
  readonly complete: (machineID: string, response: RemoteFrame.Response) => Effect.Effect<void>
  /** Fails everything in flight for a machine that went away. */
  readonly failMachine: (machineID: string, code: RelayErrorCode) => Effect.Effect<void>
  readonly inFlight: Effect.Effect<number>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Relay") {}

export const defaultTimeoutMs = 30_000

export function make(options: {
  readonly sockets: MachineSocket.Interface
  /**
   * The machine's content policy. Checked here rather than at any caller
   * because the relay is the one choke point every request crosses — a client
   * command, a replay window, and whatever is added next.
   */
  readonly metadataOnly: (machineID: string) => Effect.Effect<boolean>
  readonly timeoutMs?: number
}): Effect.Effect<Interface> {
  return Effect.sync(() => {
    const timeoutMs = options.timeoutMs ?? defaultTimeoutMs
    let counter = 0
    // Keyed by machine as well as request id: a reply from one machine can
    // never satisfy a request sent to another.
    const pending = new Map<string, Deferred.Deferred<RemoteFrame.Response, RelayError>>()
    const key = (machineID: string, requestID: string) => `${machineID}\u0000${requestID}`

    const request: Interface["request"] = (input) =>
      Effect.gen(function* () {
        if (!allowedMethods.has(input.method))
          return yield* Effect.fail(
            new RelayError({
              code: "method_not_allowed",
              message: `${input.method} is not in the relay allowlist`,
            }),
          )

        if (ContentPolicy.isContentBearing(input.method) && (yield* options.metadataOnly(input.machineID)))
          return yield* Effect.fail(
            new RelayError({
              code: ContentPolicy.metadataOnlyCode,
              message: "This machine is restricted to metadata-only relaying",
            }),
          )

        const requestID = `rq_${(counter += 1)}_${crypto.randomUUID().slice(0, 8)}`
        const deferred = yield* Deferred.make<RemoteFrame.Response, RelayError>()
        pending.set(key(input.machineID, requestID), deferred)

        const sent = yield* options.sockets.send(input.machineID, {
          t: "req",
          id: requestID,
          method: input.method,
          params: input.params,
          ...(input.idem === undefined ? {} : { idem: input.idem }),
        })

        if (!sent) {
          pending.delete(key(input.machineID, requestID))
          return yield* Effect.fail(
            new RelayError({ code: "machine_offline", message: "The machine is not connected" }),
          )
        }

        return yield* Deferred.await(deferred).pipe(
          Effect.timeout(`${timeoutMs} millis`),
          Effect.mapError(() =>
            new RelayError({ code: "timeout", message: "The machine did not answer in time" }),
          ),
          Effect.onInterrupt(() => Effect.sync(() => void pending.delete(key(input.machineID, requestID)))),
          Effect.ensuring(Effect.sync(() => void pending.delete(key(input.machineID, requestID)))),
        )
      })

    const complete: Interface["complete"] = (machineID, response) =>
      Effect.gen(function* () {
        const deferred = pending.get(key(machineID, response.id))
        if (deferred === undefined) return
        pending.delete(key(machineID, response.id))
        yield* Deferred.succeed(deferred, response)
      })

    const failMachine: Interface["failMachine"] = (machineID, code) =>
      Effect.gen(function* () {
        const prefix = `${machineID}\u0000`
        const stranded = Array.from(pending.entries()).filter(([entry]) => entry.startsWith(prefix))
        // An uncertain outcome is reported as uncertain: the caller decides
        // whether to read state back rather than being told the command failed
        // when it may well have run.
        for (const [entry, deferred] of stranded) {
          pending.delete(entry)
          yield* Deferred.fail(
            deferred,
            new RelayError({
              code,
              message: "The machine disconnected before answering; the outcome is unknown",
            }),
          ).pipe(Effect.ignore)
        }
      })

    return {
      request,
      complete,
      failMachine,
      inFlight: Effect.sync(() => pending.size),
    } satisfies Interface
  })
}

export const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const sockets = yield* MachineSocket.Service
    const machines = yield* Machines.Service
    return yield* make({
      sockets,
      metadataOnly: (machineID) => machines.metadataOnly(machineID as never),
    })
  }),
)
