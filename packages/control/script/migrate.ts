#!/usr/bin/env bun

import { Effect } from "effect"
import { ControlConfig } from "../src/config.js"
import { Database } from "../src/db.js"

/**
 * One-shot migration entry for a deployment.
 *
 * The compose `migrate` service runs this before the control plane starts, so a
 * migration that fails fails the deployment instead of being discovered by a
 * readiness probe after traffic has already been routed. It applies the same
 * guard the control plane itself applies on boot, which is what stops an older
 * image from running against a schema a newer release migrated.
 *
 * It exits 0 only when the schema is current, so it can be depended on with
 * `condition: service_completed_successfully`.
 */
const program = Effect.gen(function* () {
  const settings = yield* ControlConfig.load()
  return yield* Effect.gen(function* () {
    const db = yield* Database.Service
    const outcome = yield* db.migrate
    yield* Effect.logInfo(
      outcome.applied.length === 0
        ? `Schema is already current at version ${outcome.schemaVersion}`
        : `Applied ${outcome.applied.length} migration(s) (${outcome.applied.join(", ")}); schema version ${outcome.schemaVersion}`,
    )
  }).pipe(Effect.provide(Database.layer(settings.databaseUrl)), Effect.scoped)
})

const run = () =>
  Effect.runPromise(program).catch((cause: unknown) => {
    const message = cause instanceof Error ? cause.message : String(cause)
    console.error(`Remote control plane migration failed: ${message}`)
    process.exitCode = 1
  })

if (import.meta.main) void run()

export { program, run }
