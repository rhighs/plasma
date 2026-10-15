import { Session } from "@supercode/schema/session"
import { Watch } from "@supercode/schema/watch"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { InvalidRequestError, ServiceUnavailableError, SessionNotFoundError } from "../errors.js"

const listErrors = [ServiceUnavailableError] as const
const startErrors = [SessionNotFoundError, InvalidRequestError, ServiceUnavailableError] as const
const stopErrors = [ServiceUnavailableError] as const

/**
 * Watchers are process-local supervisors of long-running commands whose matching output is
 * queued into a Session. They are listed per Session, may be stopped, and never steer.
 */
export const WatchGroup = HttpApiGroup.make("server.watch")
  .add(
    HttpApiEndpoint.get("watch.list", "/api/watch", {
      query: { sessionID: Schema.optional(Session.ID) },
      success: Schema.Struct({ data: Schema.Array(Watch.Info) }),
      error: listErrors,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "watch.list",
        summary: "List watchers",
        description:
          "List watchers, optionally restricted to one Session. A stopped watcher keeps its row until the process drops it. Experimental: may change without compatibility guarantees.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("watch.start", "/api/watch", {
      payload: Schema.Struct({ sessionID: Session.ID, ...Watch.StartInput.fields }),
      success: Schema.Struct({ data: Watch.Info }),
      error: startErrors,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "watch.start",
        summary: "Start a watcher",
        description:
          "Supervise a command for a Session. Matching output is batched into at most one queued Session item per window; a stopped or unknown Session ends the watcher. Experimental: may change without compatibility guarantees.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("watch.stop", "/api/watch/:watchID/stop", {
      params: { watchID: Watch.ID },
      success: Schema.Struct({ data: Schema.NullOr(Watch.Info) }),
      error: stopErrors,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "watch.stop",
        summary: "Stop a watcher",
        description:
          "Stop a watcher and kill its command. Returns null when the watcher is unknown. Experimental: may change without compatibility guarantees.",
      }),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "watch",
      description: "Watcher routes.",
    }),
  )
