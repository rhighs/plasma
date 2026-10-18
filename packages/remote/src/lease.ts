export * as ConnectorLease from "./lease.js"

import { Flock } from "@supercode/util/flock"
import { Effect, Schema } from "effect"
import { join } from "node:path"

export class AlreadyRunning extends Schema.TaggedError<AlreadyRunning>()("RemoteConnectorAlreadyRunning", {
  message: Schema.String,
  directory: Schema.String,
}) {}

export interface Lease {
  readonly release: () => Promise<void>
}

/**
 * One connector per machine.
 *
 * Two connectors for one machine share its outbox — both read the same batch,
 * both send it, and the first to acknowledge deletes rows the other still
 * holds — and they fight over the socket: the control plane closes the older
 * connection when a newer one arrives, the older reconnects, and the pair
 * replace each other indefinitely while both live. The lease sits beside the
 * connector's own state, so it is per machine rather than per user or per
 * checkout.
 *
 * The wait is short on purpose: this is a refusal, not a queue.
 */
export const acquire = (
  directory: string,
  options: { readonly timeoutMs?: number } = {},
): Effect.Effect<Lease, AlreadyRunning> =>
  Effect.tryPromise({
    try: () =>
      Flock.acquire(`remote-connector:${directory}`, {
        dir: join(directory, "locks"),
        timeoutMs: options.timeoutMs ?? 250,
      }),
    catch: () =>
      new AlreadyRunning({
        message: "Another `supercode remote connect` is already running for this machine.",
        directory,
      }),
  })
