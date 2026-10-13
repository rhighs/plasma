export * as RemoteClient from "./client.js"

import { RemoteMachine } from "@supercode/schema/remote-machine"
import { RemotePairing } from "@supercode/schema/remote-pairing"
import { Effect, Schema } from "effect"

/**
 * A tiny typed client for the remote control plane.
 *
 * Hand-written rather than generated because the connector is the first
 * consumer and it needs four endpoints. When the web and mobile apps arrive
 * they will use a generated client; this one exists so the ceremony can be
 * exercised end to end today, and it decodes every response with the same
 * schemas the server encodes with.
 */
export class TransportError extends Schema.TaggedError<TransportError>()("RemoteTransportError", {
  message: Schema.String,
  status: Schema.optional(Schema.Int),
  cause: Schema.optional(Schema.Defect()),
}) {}

export interface Interface {
  readonly pairingStart: (
    input: RemotePairing.StartInput,
  ) => Effect.Effect<RemotePairing.StartResult, TransportError>
  readonly pairingPoll: (deviceCode: string) => Effect.Effect<RemotePairing.PollResult, TransportError>
  readonly machineChallenge: (
    input: RemoteMachine.ChallengeInput,
  ) => Effect.Effect<RemoteMachine.Challenge, TransportError>
}

const errorMessage = (body: unknown, status: number) => {
  if (typeof body === "object" && body !== null) {
    const message = (body as { message?: unknown }).message
    if (typeof message === "string") return message
  }
  return `Request failed with status ${status}`
}

export function make(options: { readonly baseUrl: string }): Interface {
  const baseUrl = options.baseUrl.endsWith("/") ? options.baseUrl : `${options.baseUrl}/`

  const post = <A>(schema: Schema.Codec<A, unknown>, path: string, body: unknown): Effect.Effect<A, TransportError> =>
    Effect.gen(function* () {
      const response = yield* Effect.tryPromise({
        try: (signal) =>
          fetch(new URL(path.replace(/^\//, ""), baseUrl), {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(body),
            signal,
          }),
        catch: (cause) => new TransportError({ message: "Could not reach the control plane", cause }),
      })
      const decoded = yield* Effect.tryPromise({
        try: () => response.json() as Promise<unknown>,
        catch: (cause) => new TransportError({ message: "The control plane returned an unreadable body", cause }),
      })
      if (!response.ok)
        return yield* Effect.fail(
          new TransportError({ message: errorMessage(decoded, response.status), status: response.status }),
        )
      return yield* Schema.decodeUnknownEffect(schema)(decoded).pipe(
        Effect.mapError(
          (cause) =>
            new TransportError({
              message: "The control plane returned a body this client does not understand",
              cause,
            }),
        ),
      )
    })

  return {
    pairingStart: (input) => post(RemotePairing.StartResult, "/api/remote/pairing", input),
    pairingPoll: (deviceCode) => post(RemotePairing.PollResult, "/api/remote/pairing/poll", { device_code: deviceCode }),
    machineChallenge: (input) => post(RemoteMachine.Challenge, "/api/remote/machine/challenge", input),
  }
}
