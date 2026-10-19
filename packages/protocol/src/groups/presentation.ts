import { Presentation } from "@supercode/schema/presentation"
import { Session } from "@supercode/schema/session"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { SessionNotFoundError } from "../errors.js"

const errors = [SessionNotFoundError] as const

export const PresentationGroup = HttpApiGroup.make("server.presentation")
  .add(
    HttpApiEndpoint.get("presentation.get", "/api/presentation/:sessionID", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Presentation.Descriptor }),
      error: errors,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "presentation.get",
        summary: "Get the execution card descriptor",
        description:
          "Return the server-owned, revision-fenced card descriptor for a Session. The descriptor is derived from the projected Session, so reconnects and replays observe the same revision. Experimental: may change without compatibility guarantees.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("presentation.act", "/api/presentation/:sessionID/action", {
      params: { sessionID: Session.ID },
      payload: Presentation.ActInput,
      success: Schema.Struct({ data: Presentation.Outcome }),
      error: errors,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "presentation.act",
        summary: "Run a card action",
        description:
          "Run one named action of the current descriptor. The action is rejected when the descriptor, version or revision no longer matches or the action is not offered, and a retried client key replays the recorded outcome without repeating the action. Experimental: may change without compatibility guarantees.",
      }),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "presentation",
      description: "Presentation descriptor routes.",
    }),
  )
