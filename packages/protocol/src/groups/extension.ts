import { Extension } from "@supercode/schema/extension"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { InvalidRequestError } from "../errors.js"

const params = { id: Schema.String }
const Ok = Schema.Struct({ data: Extension.Entry })

export const ExtensionGroup = HttpApiGroup.make("server.extension")
  .add(
    HttpApiEndpoint.get("extension.list", "/api/extension", {
      success: Schema.Struct({ data: Schema.Array(Extension.Entry) }).annotate({
        identifier: "ExtensionListResponse",
      }),
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "extension.list",
        summary: "List extensions",
        description:
          "List installed extensions with their status, requested permissions and granted permissions. Status is derived from integrity, host compatibility, enablement and grants.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.put("extension.enabled", "/api/extension/:id/enabled", {
      params,
      payload: Extension.Enabled,
      success: Ok.annotate({ identifier: "ExtensionResponse" }),
      error: [InvalidRequestError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "extension.enabled",
        summary: "Enable or disable an extension",
        description: "Enable or disable an installed extension. An unknown extension is an invalid request.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("extension.grant", "/api/extension/:id/grant", {
      params,
      payload: Extension.Permissions,
      success: Ok.annotate({ identifier: "ExtensionGrantResponse" }),
      error: [InvalidRequestError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "extension.grant",
        summary: "Grant extension permissions",
        description:
          "Grant permissions the extension's manifest requests. A permission the manifest does not request is rejected.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("extension.revoke", "/api/extension/:id/revoke", {
      params,
      payload: Extension.Permissions,
      success: Ok.annotate({ identifier: "ExtensionRevokeResponse" }),
      error: [InvalidRequestError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "extension.revoke",
        summary: "Revoke extension permissions",
        description: "Revoke previously granted permissions. The extension reports needs-grant afterwards.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.delete("extension.uninstall", "/api/extension/:id", {
      params,
      success: Schema.Struct({ data: Schema.Struct({ id: Schema.String }) }).annotate({
        identifier: "ExtensionUninstallResponse",
      }),
      error: InvalidRequestError,
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "extension.uninstall",
        summary: "Uninstall an extension",
        description: "Remove an installed extension and its stored versions.",
      }),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "extension",
      description: "Installed extension management routes.",
    }),
  )
