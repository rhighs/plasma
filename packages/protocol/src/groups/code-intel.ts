import { CodeView } from "@supercode/schema/code-view"
import { Location } from "@supercode/schema/location"
import { Lsp } from "@supercode/schema/lsp"
import { Wiki } from "@supercode/schema/wiki"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { ConflictError, FileNotFoundError, InvalidRequestError, ServiceUnavailableError } from "../errors.js"
import { LocationQuery, locationQueryOpenApi } from "./location.js"

const CapabilityQuery = Schema.Struct({
  ...LocationQuery.fields,
  file: Schema.String,
})

const WikiReadQuery = Schema.Struct({
  ...LocationQuery.fields,
  path: Schema.String,
})

export const LspGroup = HttpApiGroup.make("server.lsp")
  .add(
    HttpApiEndpoint.get("lsp.capabilities", "/api/lsp/capabilities", {
      query: CapabilityQuery,
      success: Location.response(Lsp.Capability),
      error: ServiceUnavailableError,
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "lsp.capabilities",
          summary: "Language server capabilities",
          description:
            "Report which semantic operations the configured language server for the file supports. A file with no configured server reports none.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.post("lsp.query", "/api/lsp/query", {
      query: LocationQuery,
      payload: Lsp.Query,
      success: Location.response(Lsp.Result),
      error: [ConflictError, FileNotFoundError, ServiceUnavailableError],
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "lsp.query",
          summary: "Navigate symbols",
          description:
            "Go to definition, find references or list symbols through the configured language server, optionally against an unsaved buffer. Results with semantic false are labelled text matches. A revision that no longer matches the content is a conflict.",
        }),
      ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "lsp",
      description: "Location-scoped language server navigation routes.",
    }),
  )

export const WikiGroup = HttpApiGroup.make("server.wiki")
  .add(
    HttpApiEndpoint.get("wiki.list", "/api/wiki", {
      query: LocationQuery,
      success: Location.response(Wiki.Index),
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "wiki.list",
          summary: "List wiki pages",
          description: "List the generated wiki pages of the location. An absent wiki is an empty index.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.get("wiki.read", "/api/wiki/page", {
      query: WikiReadQuery,
      success: Location.response(Wiki.Content),
      error: [InvalidRequestError, FileNotFoundError],
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "wiki.read",
          summary: "Read wiki page",
          description:
            "Read one generated wiki page by its path relative to the wiki root. The wiki is read-only and the path cannot leave the wiki root.",
        }),
      ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "wiki",
      description: "Read-only access to generated wiki pages.",
    }),
  )

export const CodeViewGroup = HttpApiGroup.make("server.codeview")
  .add(
    HttpApiEndpoint.post("codeview.ack", "/api/codeview/ack", {
      query: LocationQuery,
      payload: CodeView.Ack,
      success: Location.response(Schema.Struct({ commandID: Schema.String })),
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "codeview.ack",
          summary: "Acknowledge code view command",
          description:
            "A client reports whether it applied, deferred or rejected an agent code view command. The agent is told it was shown only on an applied outcome.",
        }),
      ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "codeview",
      description: "Client acknowledgements for agent code layout commands.",
    }),
  )
