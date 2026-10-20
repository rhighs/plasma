export * as ServerFetch from "./fetch"

import { Context, Effect, Layer } from "effect"
import { HttpEffect, HttpMiddleware, HttpRouter, HttpServer } from "effect/unstable/http"
import { SessionRestart } from "@supercode/core/session/execution/restart"
import { Workflow } from "@supercode/core/workflow"
import { HarnessRecovery } from "@supercode/core/harness/recovery"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { isAllowedCorsOrigin } from "./cors"
import { createRoutes } from "./routes"
import type { ServerOptions } from "./options"

export interface BootOptions {
  /** Service replacements applied after the standard set, so later entries win. */
  readonly overrides?: LayerNode.Replacements
}

/**
 * Web-standard fetch handler for the HttpApi routes, with no listener or signal handlers.
 * Builds eagerly inside the caller's `Scope`: a lazy first-request build wedges every later request if that request aborts mid-build (Effect-TS/effect#6319).
 * Without `options.password` it serves unauthenticated, so the embedder must add access control.
 */
export const make = Effect.fn("ServerFetch.make")(function* (options: ServerOptions = {}, boot: BootOptions = {}) {
  const context = yield* Layer.build(
    createRoutes(options, () => [], boot.overrides ?? []).pipe(Layer.provide(HttpServer.layerServices)),
  )
  // Finish reconstructing durable ownership before requests can mutate recovered work.
  // Harness recovery only records that an earlier process lost ownership; it never
  // adopts a provider child or routes through native Session recovery.
  yield* Context.get(context, HarnessRecovery.Service).sweep
  // Session drains continue asynchronously after their Job records have been installed.
  yield* Context.get(context, SessionRestart.Service).resumeSuspendedSessions.pipe(
    Effect.andThen(Context.get(context, Workflow.Service).resumeRestarted),
  )
  return Context.get(context, HttpRouter.HttpRouter)
    .asHttpEffect()
    .pipe(
      HttpMiddleware.cors({ allowedOrigins: (origin) => isAllowedCorsOrigin(origin, options), maxAge: 86_400 }),
      HttpEffect.toWebHandlerWith(context),
    )
})
