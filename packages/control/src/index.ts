#!/usr/bin/env bun

import { Effect, Layer } from "effect"
import { ControlConfig, ConfigError } from "./config.js"
import { DbError } from "./db.js"
import { makeAppLayer, serve } from "./server.js"

// `serve` discharges request-scoped service markers that `Layer.build` cannot see through, so the requirement is narrowed here.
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
