import { Aclp } from "@plasma/schema/aclp"
import { Location } from "@plasma/schema/location"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { LocationQuery, locationQueryOpenApi } from "./location.js"

export const AclpGroup = HttpApiGroup.make("server.aclp").add(
  HttpApiEndpoint.get("aclp.list", "/api/aclp", {
    query: LocationQuery,
    success: Location.response(Schema.Array(Aclp.Provider)),
  })
    .annotateMerge(locationQueryOpenApi)
    .annotateMerge(
      OpenApi.annotations({
        identifier: "aclp.list",
        summary: "List context providers",
        description:
          "Retrieve configured context providers with their budgets and connection state. Environment values are never returned.",
      }),
    ),
)
