import { Theme } from "@supercode/schema/theme"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"

export const ThemeGroup = HttpApiGroup.make("server.theme")
  .add(
    HttpApiEndpoint.get("theme.list", "/api/theme", {
      success: Schema.Struct({ data: Theme.List }).annotate({ identifier: "ThemeListResponse" }),
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "theme.list",
        summary: "List themes",
        description:
          "List validated declarative themes from the user's themes directory and from enabled extensions, resolved to flat semantic colors per mode, plus the themes that failed validation.",
      }),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "theme",
      description: "Declarative theme routes.",
    }),
  )
