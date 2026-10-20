import { Csp } from "@supercode/schema/csp"
import { Location } from "@supercode/schema/location"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { LocationQuery, locationQueryOpenApi } from "./location.js"

export const CspGroup = HttpApiGroup.make("server.csp").add(
  HttpApiEndpoint.get("csp.list", "/api/csp", {
    query: LocationQuery,
    success: Location.response(Schema.Array(Csp.Provider)),
  })
    .annotateMerge(locationQueryOpenApi)
    .annotateMerge(
      OpenApi.annotations({
        identifier: "csp.list",
        summary: "List context providers",
        description:
          "Retrieve configured context providers with their budgets and connection state. Environment values are never returned.",
      }),
    ),
)
