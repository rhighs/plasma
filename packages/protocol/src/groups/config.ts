import { Config } from "@supercode/schema/config"
import { ConfigShell } from "@supercode/schema/config/shell"
import { ConfigSettings } from "@supercode/schema/config/settings"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, HttpApiSchema, OpenApi } from "effect/unstable/httpapi"
import {
  ConfigGlobalInvalidError,
  ConfigInvalidError,
  InvalidRequestError,
  ServiceUnavailableError,
} from "../errors.js"
import { LocationQuery, locationQueryOpenApi } from "./location.js"

export const ConfigGroup = HttpApiGroup.make("server.config")
  .add(
    HttpApiEndpoint.get("config.safeSettings", "/api/config/settings", {
      query: LocationQuery,
      success: ConfigSettings.Summary,
      error: ServiceUnavailableError,
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "config.safeSettings",
          summary: "Get safe location-effective settings",
          description:
            "Return only catalog-verified model selections and safe metadata, not expanded configuration or credentials.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.patch("config.updateSafeSettings", "/api/config/settings", {
      payload: ConfigSettings.Patch,
      success: HttpApiSchema.NoContent,
      error: [InvalidRequestError, ConfigInvalidError, ConfigGlobalInvalidError, ServiceUnavailableError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "config.updateSafeSettings",
        summary: "Update safe global settings",
        description:
          "Patch only global model selections verified against the current model catalog; project overrides are unchanged.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("config.get", "/api/config", {
      query: LocationQuery,
      success: Schema.Array(Config.Entry),
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "config.get",
          summary: "Get configuration",
          description:
            "Return configuration documents and discovery sources for the requested location, from lowest to highest priority.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.get("config.shells", "/api/config/shell", {
      success: Schema.Array(ConfigShell.Option),
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "config.shells",
        summary: "List available shells",
        description: "Return shells available to terminal and agent execution.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.patch("config.update", "/api/experimental/config", {
      payload: Config.Patch,
      success: HttpApiSchema.NoContent,
      error: [ConfigInvalidError, ConfigGlobalInvalidError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "experimental.config.update",
        summary: "Update global configuration",
        description:
          "Patch supported fields in the highest-precedence global configuration document. Responds after the resulting reload completes.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("config.global", "/api/experimental/config/global", {
      success: Schema.Record(Schema.String, Schema.Json),
      error: ConfigGlobalInvalidError,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "experimental.config.global",
        summary: "Get global configuration document",
        description:
          "Return the highest-precedence global configuration document as written, before variable substitution and normalization.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "config", description: "Location-scoped configuration routes." }))
