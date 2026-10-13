#!/usr/bin/env bun

import { Effect, Layer } from "effect"
import { ControlConfig, ConfigError } from "./config.js"
import { DbError } from "./db.js"
import { makeAppLayer, serve } from "./server.js"

/**
 * Entrypoint for the remote control plane.
 *
 * Configuration comes from the environment; there is no config file. The
 * process publishes readiness only once migrations are current, and it exits
 * cleanly on SIGTERM so a container stop does not leave sockets half-open —
 * machines and clients are expected to reconnect regardless.
 *
 * `serve` builds the routed application eagerly inside its own scope and hands
 * it to the runtime's HTTP server, exactly as `ServerFetch.make` does. That
 * eager build discharges request-scoped service markers the type system cannot
 * see through `Layer.build`, so the requirement is narrowed here rather than
 * leaking an uninhabited marker into the entrypoint.
 */
type ServeFailure = ConfigError | DbError

const program = Effect.gen(function* () {
  const settings = yield* ControlConfig.load()
  const started = serve(settings) as Effect.Effect<string, ServeFailure>
  return yield* started.pipe(Effect.provide(makeAppLayer(settings)), Effect.scoped)
})

const run = () =>
  Effect.runPromise(program).catch((cause: unknown) => {
    const message = cause instanceof Error ? cause.message : String(cause)
    console.error(`Remote control plane failed to start: ${message}`)
    process.exitCode = 1
  })

if (import.meta.main) void run()

export { Layer, program, run }
