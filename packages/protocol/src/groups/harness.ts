import { Harness } from "@supercode/schema/harness"
import { Location } from "@supercode/schema/location"
import { NonNegativeInt, PositiveInt } from "@supercode/schema/schema"
import { Session } from "@supercode/schema/session"
import { Context, Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, HttpApiMiddleware, OpenApi } from "effect/unstable/httpapi"
import {
  ConflictError,
  InvalidCursorError,
  InvalidRequestError,
  ServiceUnavailableError,
  SessionNotFoundError,
} from "../errors.js"
import { LocationQuery, locationQueryOpenApi } from "./location.js"

const strict = <S extends Schema.Top>(schema: S) => schema.annotate({ parseOptions: { onExcessProperty: "error" } })

const HarnessLocation = strict(Location.PublicRef).annotate({ identifier: "Harness.Location" })

const HarnessPublicProviderConfig = Schema.Struct({
  enabled: Schema.Boolean.pipe(Schema.optional),
}).annotate({ identifier: "Harness.PublicProviderConfig" })

/** Safe configuration metadata only; launch paths, profiles, credentials, and environments never cross this boundary. */
export const HarnessPublicConfig = Schema.Struct({
  enabled: Schema.Boolean.pipe(Schema.optional),
  default: Harness.Provider.pipe(Schema.optional),
  providers: Schema.Struct({
    codex: HarnessPublicProviderConfig.pipe(Schema.optional),
    claude: HarnessPublicProviderConfig.pipe(Schema.optional),
  }).pipe(Schema.optional),
}).annotate({ identifier: "Harness.PublicConfig" })

export const HarnessCreatePayload = strict(
  Schema.Struct({
    provider: Harness.Provider,
    title: Schema.String.pipe(Schema.optional),
    location: HarnessLocation.pipe(Schema.optional),
  }),
).annotate({ identifier: "Harness.CreatePayload" })

const HarnessRunInput = {
  id: Harness.RunID.pipe(Schema.optional),
  text: Schema.String,
}

/** A caller may reuse an admitted run ID to retry the same durable submission. */
export const HarnessRunPayload = strict(Schema.Struct(HarnessRunInput)).annotate({ identifier: "Harness.RunPayload" })

/** Steering is intentionally text-only: clients cannot forward provider-native controls. */
export const HarnessSteerPayload = strict(Schema.Struct(HarnessRunInput)).annotate({
  identifier: "Harness.SteerPayload",
})

/**
 * The server maps this provider-neutral answer onto the persisted interaction.
 * It accepts no provider method, command, or opaque control payload.
 */
export const HarnessResponsePayload = strict(
  Schema.Struct({
    outcome: Schema.Literals(["accepted", "declined"]),
    answer: Schema.String.pipe(Schema.optional),
  }),
).annotate({ identifier: "Harness.ResponsePayload" })

export const HarnessLogQuery = strict(
  Schema.Struct({
    after: Schema.NumberFromString.pipe(Schema.decodeTo(NonNegativeInt), Schema.optional),
    limit: Schema.NumberFromString.pipe(Schema.decodeTo(PositiveInt), Schema.optional),
  }),
).annotate({ identifier: "Harness.LogQuery" })

export const HarnessDetail = Schema.Struct({
  snapshot: Harness.Snapshot,
  capability: Harness.CapabilitySnapshot,
}).annotate({ identifier: "Harness.Detail" })

const HarnessCapabilitiesResponse = Schema.Struct({
  data: Schema.Array(Harness.CapabilitySnapshot),
}).annotate({ identifier: "Harness.CapabilitiesResponse" })

const HarnessConfigResponse = Schema.Struct({
  data: HarnessPublicConfig,
}).annotate({ identifier: "Harness.ConfigResponse" })

const HarnessDetailResponse = Schema.Struct({ data: HarnessDetail }).annotate({ identifier: "Harness.DetailResponse" })
const HarnessSnapshotResponse = Schema.Struct({ data: Harness.Snapshot }).annotate({
  identifier: "Harness.SnapshotResponse",
})
const HarnessRunResponse = Schema.Struct({ data: Harness.Run }).annotate({ identifier: "Harness.RunResponse" })
const HarnessSteerResponse = Schema.Struct({ accepted: Schema.Boolean }).annotate({
  identifier: "Harness.SteerResponse",
})
const HarnessInterruptResponse = Schema.Struct({ interrupted: Schema.Boolean }).annotate({
  identifier: "Harness.InterruptResponse",
})
const HarnessInteractionResponse = Schema.Struct({ data: Harness.InteractionState }).annotate({
  identifier: "Harness.InteractionResponse",
})
const HarnessLogResponse = Schema.Struct({ data: Schema.Array(Harness.LogEntry) }).annotate({
  identifier: "Harness.LogResponse",
})

const sessionErrors = [InvalidRequestError, SessionNotFoundError, ServiceUnavailableError] as const
const mutationErrors = [ConflictError, ...sessionErrors] as const
const SessionParams = { sessionID: Session.ID }
const InteractionParams = { ...SessionParams, interactionID: Harness.InteractionID }

const docs = (identifier: string, summary: string, description: string) =>
  OpenApi.annotations({ identifier, summary, description })

export const makeHarnessGroup = <
  LocationId extends HttpApiMiddleware.AnyId,
  LocationService,
  SessionLocationId extends HttpApiMiddleware.AnyId,
  SessionLocationService,
>(
  locationMiddleware: Context.Key<LocationId, LocationService>,
  sessionLocationMiddleware: Context.Key<SessionLocationId, SessionLocationService>,
) =>
  HttpApiGroup.make("server.harness")
    .add(
      HttpApiEndpoint.get("harness.capability", "/api/harness/capability", {
        query: LocationQuery,
        success: HarnessCapabilitiesResponse,
      })
        .middleware(locationMiddleware)
        .annotateMerge(locationQueryOpenApi)
        .annotateMerge(
          docs(
            "harness.capability",
            "List harness capabilities",
            "Return server-derived readiness for the requested directory, redacted verified version and protocol capability evidence, and supported controls without exposing provider credentials, profile references, executable paths, raw probe output, or environment values.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.get("harness.config", "/api/harness/config", {
        query: LocationQuery,
        success: HarnessConfigResponse,
      })
        .middleware(locationMiddleware)
        .annotateMerge(locationQueryOpenApi)
        .annotateMerge(
          docs(
            "harness.config",
            "Get public harness configuration",
            "Return public enablement and default-provider metadata resolved for the requested directory. Server-local launch references and credentials are omitted.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.post("harness.create", "/api/harness", {
        payload: HarnessCreatePayload,
        success: HarnessDetailResponse,
        error: [ConflictError, InvalidRequestError, ServiceUnavailableError],
      }).annotateMerge(
        docs(
          "harness.create",
          "Create harness session",
          "Create a server-owned local harness session at the supplied directory for a configured provider. The request accepts neither workspace placement nor launch settings.",
        ),
      ),
    )
    .add(
      HttpApiEndpoint.get("harness.detail", "/api/harness/:sessionID", {
        params: SessionParams,
        success: HarnessDetailResponse,
        error: sessionErrors,
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.detail",
            "Get harness detail",
            "Return the server-derived capability matrix with the current durable harness projection.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.get("harness.snapshot", "/api/harness/:sessionID/snapshot", {
        params: SessionParams,
        success: HarnessSnapshotResponse,
        error: sessionErrors,
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.snapshot",
            "Get harness snapshot",
            "Read one durable projection and its replay watermark from the same ordered boundary.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.get("harness.log", "/api/harness/:sessionID/log", {
        params: SessionParams,
        query: HarnessLogQuery,
        success: HarnessLogResponse,
        error: [InvalidCursorError, ...sessionErrors],
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.log",
            "Read harness replay log",
            "Read normalized durable facts strictly after an exclusive watermark. An invalid cursor requires a fresh snapshot.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.post("harness.run", "/api/harness/:sessionID/run", {
        params: SessionParams,
        payload: HarnessRunPayload,
        success: HarnessRunResponse,
        error: mutationErrors,
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.run",
            "Submit harness run",
            "Durably admit provider-neutral text before dispatching it to a server-owned provider launch. Reusing an admitted run ID is idempotent.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.post("harness.steer", "/api/harness/:sessionID/steer", {
        params: SessionParams,
        payload: HarnessSteerPayload,
        success: HarnessSteerResponse,
        error: mutationErrors,
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.steer",
            "Steer harness run",
            "Submit an allowed text steer to the active provider run without exposing provider-native controls.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.post("harness.interrupt", "/api/harness/:sessionID/interrupt", {
        params: SessionParams,
        success: HarnessInterruptResponse,
        error: sessionErrors,
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.interrupt",
            "Interrupt harness run",
            "Stop only an active server-owned provider launch. Idle sessions return interrupted=false.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.post(
        "harness.interaction.respond",
        "/api/harness/:sessionID/interaction/:interactionID/respond",
        {
          params: InteractionParams,
          payload: HarnessResponsePayload,
          success: HarnessInteractionResponse,
          error: mutationErrors,
        },
      )
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.interaction.respond",
            "Respond to harness interaction",
            "Apply one provider-neutral answer to the matching persisted interaction. Repeated equivalent replies are idempotent; competing replies conflict.",
          ),
        ),
    )
    .add(
      HttpApiEndpoint.post("harness.recover", "/api/harness/:sessionID/recover", {
        params: SessionParams,
        success: HarnessDetailResponse,
        error: mutationErrors,
      })
        .middleware(sessionLocationMiddleware)
        .annotateMerge(
          docs(
            "harness.recover",
            "Recover harness conversation",
            "Explicitly reconcile a recorded provider conversation after recovery is required. It never adopts a discovered process or replays uncertain input.",
          ),
        ),
    )
    .annotateMerge(
      OpenApi.annotations({
        title: "harness",
        description: "Server-owned, provider-neutral Codex and Claude harness sessions.",
      }),
    )
