import { Schema } from "effect"
import { DateTimeUtcFromMillis, NonNegativeInt } from "@supercode/schema/schema"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"

/**
 * Liveness and readiness. Split deliberately: `/healthz` answers without
 * touching any dependency, so a process that cannot reach Postgres is still
 * reported as alive but never as ready.
 */
export const ServerState = Schema.Literals(["starting", "ready", "stopping", "failed"]).annotate({
  identifier: "RemoteHealth.ServerState",
})

export const Live = Schema.Struct({
  status: Schema.Literal("ok"),
  version: Schema.String,
  started: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteHealth.Live" })

export const Readiness = Schema.Struct({
  status: ServerState,
  database: Schema.Literals(["connected", "unreachable", "unknown"]),
  migrations: Schema.Literals(["current", "pending", "unknown"]),
  schema_version: NonNegativeInt,
  checked: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteHealth.Readiness" })

export const HealthGroup = HttpApiGroup.make("remote.health")
  .add(
    HttpApiEndpoint.get("health.live", "/healthz", { success: Live }).annotateMerge(
      OpenApi.annotations({
        identifier: "health.live",
        summary: "Liveness probe",
        description: "Reports that the process is running. Never touches the database.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("health.ready", "/readyz", { success: Readiness }).annotateMerge(
      OpenApi.annotations({
        identifier: "health.ready",
        summary: "Readiness probe",
        description:
          "Reports whether the service can serve traffic: the database must be reachable and migrations current. Stays non-ready during a rollout until the schema matches the image.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "health", description: "Liveness and readiness probes." }))
