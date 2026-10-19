import { Location } from "@supercode/core/location"
import { LocationServiceMap } from "@supercode/core/location-services"
import { AbsolutePath } from "@supercode/core/schema"
import { Plugin } from "@supercode/core/plugin"
import { Session } from "@supercode/core/session"
import { InvalidRequestError, ServiceUnavailableError } from "@supercode/protocol/errors"
import os from "node:os"
import path from "node:path"
import { Effect, Layer, Schema } from "effect"
import { HttpServerRequest } from "effect/unstable/http"
import { HttpApiMiddleware } from "effect/unstable/httpapi"
import { missingSession } from "./handlers/session-error"

export type LocationServices = Layer.Success<ReturnType<(typeof LocationServiceMap.Service)["get"]>>

export class LocationMiddleware extends HttpApiMiddleware.Service<LocationMiddleware, { provides: LocationServices }>()(
  "@supercode/HttpApiLocation",
) {}

/**
 * Catalog reads (models, providers, agents, commands) wait for plugin activation to settle instead of answering with
 * the partial catalog of a cold start or of a reload in progress, and report 503 while it is still loading.
 */
export const catalogReady = Plugin.awaitActivation.pipe(
  Effect.timeoutOrElse({
    duration: "10 seconds",
    orElse: () =>
      Effect.fail(
        new ServiceUnavailableError({
          service: "catalog",
          message: "The catalog is still loading: plugins have not finished activating",
        }),
      ),
  }),
)

export function response<A, E, R>(data: Effect.Effect<A, E, R>) {
  return Effect.gen(function* () {
    const location = yield* Location.Service
    return {
      location: new Location.Info({
        directory: location.directory,
        project: location.project,
      }),
      data: yield* data,
    }
  })
}

const decodeSessionID = Schema.decodeUnknownEffect(Session.ID)

export const sessionInfo = Effect.fnUntraced(function* (sessions: Session.Interface, sessionID: unknown) {
  const id = yield* decodeSessionID(sessionID).pipe(
    Effect.mapError(() => new InvalidRequestError({ message: "Invalid session ID", field: "sessionID" })),
  )
  return yield* sessions.get(id).pipe(Effect.catchTag("Session.NotFoundError", missingSession))
})

export function requestRef(request: HttpServerRequest.HttpServerRequest): Location.Ref {
  const query = new URL(request.url, "http://localhost").searchParams
  const directory =
    query.get("location[directory]") ||
    (request.headers["x-supercode-directory"] ? decode(request.headers["x-supercode-directory"]) : process.cwd())
  return Location.Ref.make({
    directory: AbsolutePath.make(expandHome(directory)),
  })
}

function expandHome(directory: string) {
  if (directory === "~") return os.homedir()
  if (directory.startsWith("~/")) return path.join(os.homedir(), directory.slice(2))
  return directory
}

function decode(input: string) {
  try {
    return decodeURIComponent(input)
  } catch {
    return input
  }
}

export const layer = Layer.effect(
  LocationMiddleware,
  Effect.gen(function* () {
    const locations = yield* LocationServiceMap.Service
    return LocationMiddleware.of((effect) =>
      Effect.gen(function* () {
        const request = yield* HttpServerRequest.HttpServerRequest
        return yield* effect.pipe(Effect.provide(locations.get(requestRef(request))))
      }),
    )
  }),
)
