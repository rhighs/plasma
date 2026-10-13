export * as Status from "./status.js"

import { Context, Effect, Layer, Ref } from "effect"

export type State =
  | { readonly type: "starting" }
  | { readonly type: "ready" }
  | { readonly type: "stopping" }
  | { readonly type: "failed" }

export interface Interface {
  readonly current: Effect.Effect<State>
  readonly ready: Effect.Effect<void>
  readonly fail: Effect.Effect<void>
  readonly beginStopping: Effect.Effect<void>
}

/**
 * The same four states the local server uses, so an operator reads one
 * vocabulary across both processes. Readiness is deliberately separate from
 * liveness: a process that cannot reach Postgres is alive but must never be
 * routed to.
 */
export class Service extends Context.Service<Service, Interface>()("@supercode/control/Status") {}

export const make = Effect.fnUntraced(function* (options: { readonly initial?: State } = {}) {
  const current = yield* Ref.make<State>(options.initial ?? { type: "starting" })
  return {
    current: Ref.get(current),
    ready: Ref.update(current, (state): State => (state.type === "starting" ? { type: "ready" } : state)),
    fail: Ref.update(current, (state): State => (state.type === "starting" ? { type: "failed" } : state)),
    beginStopping: Ref.update(current, (state): State => (state.type === "stopping" ? state : { type: "stopping" })),
  } satisfies Interface
})

export const layer = Layer.effect(Service, make())
