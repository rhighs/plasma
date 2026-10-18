export * as Pair from "./pair.js"

import { RemotePairing } from "@supercode/schema/remote-pairing"
import { Effect, Schema } from "effect"
import { RemoteClient, TransportError } from "./client.js"
import { Enrollment } from "./enrollment.js"
import { Identity, KeyError } from "./identity.js"

/**
 * The machine half of the pairing ceremony.
 *
 * The connector — not the control plane and not the user's editor — owns this:
 * it mints the key, shows the human code, waits for approval, and stores what
 * it learned. Nothing here can complete without a signed-in account approving
 * from an app, which is the whole point of the ceremony.
 */
export interface Options {
  readonly serverURL: string
  readonly name?: string
  /** Called once with the code a human must enter, and where to enter it. */
  readonly onPrompt: (prompt: { readonly userCode: string; readonly verificationURL: string }) => Effect.Effect<void>
  readonly pollIntervalMs?: number
  readonly timeoutMs?: number
  readonly sleep?: (millis: number) => Effect.Effect<void>
}

export class Denied extends Schema.TaggedError<Denied>()("RemotePairingDenied", {
  message: Schema.String,
}) {}

export class Expired extends Schema.TaggedError<Expired>()("RemotePairingExpired", {
  message: Schema.String,
}) {}

export class TimedOut extends Schema.TaggedError<TimedOut>()("RemotePairingTimedOut", {
  message: Schema.String,
}) {}

export type Failure = TransportError | KeyError | Denied | Expired | TimedOut

const defaultPollInterval = 3_000
const defaultTimeout = 10 * 60 * 1000

const machineName = () => {
  const host = process.env.HOSTNAME ?? "machine"
  return host.replace(/\.local$/, "").slice(0, 120) || "machine"
}

export const pair = (options: Options): Effect.Effect<Enrollment.Info, Failure> =>
  Effect.gen(function* () {
    const key = yield* Identity.loadOrCreate
    const client = RemoteClient.make({ baseUrl: options.serverURL })
    const sleep = options.sleep ?? ((millis: number) => Effect.sleep(millis))
    const interval = options.pollIntervalMs ?? defaultPollInterval
    const deadline = Date.now() + (options.timeoutMs ?? defaultTimeout)

    const started = yield* client.pairingStart({
      public_key: key.publicKey,
      algorithm: "ed25519",
      machine_name: options.name ?? machineName(),
      hostname: process.env.HOSTNAME,
      os: process.platform,
      arch: process.arch,
      version: process.env.SUPERCODE_VERSION,
    })

    yield* options.onPrompt({
      userCode: started.user_code,
      verificationURL: started.verification_url,
    })

    // Polling rather than a socket: the machine has no credential worth
    // holding open yet, and a poll that fails to reach the control plane is
    // retried rather than treated as a decision.
    while (Date.now() < deadline) {
      yield* sleep(interval)
      const result = yield* client
        .pairingPoll(started.device_code)
        .pipe(Effect.catchTag("RemoteTransportError", () => Effect.succeed(undefined)))
      if (result === undefined) continue
      if (result.status === "pending") continue
      if (result.status === "denied")
        return yield* Effect.fail(new Denied({ message: "The pairing request was denied" }))
      if (result.status === "expired")
        return yield* Effect.fail(new Expired({ message: "The pairing code expired before it was approved" }))
      if (result.status === "consumed")
        return yield* Effect.fail(new Expired({ message: "This pairing request was already completed" }))
      const enrollment: Enrollment.Info = {
        machineID: result.enrollment.machine_id,
        name: result.enrollment.name,
        serverURL: options.serverURL,
        serverPublicKey: result.enrollment.server_public_key,
        generation: result.enrollment.generation,
        paired: Date.now(),
      }
      yield* Enrollment.write(enrollment)
      return enrollment
    }

    return yield* Effect.fail(
      new TimedOut({
        message: `Not approved within ${Math.round((options.timeoutMs ?? defaultTimeout) / 60000)} minutes`,
      }),
    )
  })

export { RemotePairing }
