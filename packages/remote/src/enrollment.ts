export * as Enrollment from "./enrollment.js"

import { Effect, Schema } from "effect"
import { rm } from "node:fs/promises"
import { KeyError, enrollmentFile, readSecret, writeSecret } from "./identity.js"

/**
 * What this machine learned at pairing time. The server public key is stored
 * now even though only the relay will use it yet: re-pairing every machine to
 * learn it later would be the alternative.
 */
export interface Info {
  readonly machineID: string
  readonly name: string
  readonly serverURL: string
  readonly serverPublicKey: string
  readonly generation: number
  readonly paired: number
}

const InfoJson = Schema.fromJsonString(
  Schema.Struct({
    machineID: Schema.String,
    name: Schema.String,
    serverURL: Schema.String,
    serverPublicKey: Schema.String,
    generation: Schema.Number,
    paired: Schema.Number,
  }),
)

export class NotFound extends Schema.TaggedError<NotFound>()("RemoteEnrollmentNotFound", {
  message: Schema.String,
  file: Schema.String,
}) {}

export const read: Effect.Effect<Info, NotFound> = Effect.gen(function* () {
  const contents = yield* readSecret(enrollmentFile)
  if (contents._tag === "None")
    return yield* Effect.fail(new NotFound({ message: "This machine is not paired", file: enrollmentFile }))
  return yield* Schema.decodeUnknownEffect(InfoJson)(contents.value).pipe(
    Effect.mapError(
      () => new NotFound({ message: `Unreadable enrollment at ${enrollmentFile}`, file: enrollmentFile }),
    ),
  )
})

export const write = (info: Info): Effect.Effect<void, KeyError> =>
  writeSecret(enrollmentFile, JSON.stringify(info, null, 2))

export const remove: Effect.Effect<void> = Effect.tryPromise({
  try: () => rm(enrollmentFile, { force: true }),
  catch: () => undefined,
}).pipe(Effect.ignore)
