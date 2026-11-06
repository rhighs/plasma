import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"

const Run = Schema.Struct({
  text: Schema.String,
  style: Schema.optional(Schema.String),
  bold: Schema.optional(Schema.Boolean),
  italic: Schema.optional(Schema.Boolean),
}).annotate({ identifier: "MermaidRun" })

const Diagram = Schema.Struct({
  kind: Schema.String,
  lines: Schema.Array(Schema.Array(Run)),
}).annotate({ identifier: "MermaidDiagram" })

export const MermaidGroup = HttpApiGroup.make("server.mermaid")
  .add(
    HttpApiEndpoint.post("mermaid.render", "/api/mermaid", {
      payload: Schema.Struct({ source: Schema.String, width: Schema.Int }),
      success: Schema.Struct({ data: Schema.NullOr(Diagram) }).annotate({ identifier: "MermaidRenderResponse" }),
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "mermaid.render",
        summary: "Render a Mermaid diagram as text",
        description:
          "Lay out a Mermaid flowchart, sequence, state, gantt, gitGraph or timeline diagram as terminal text no wider than the given width, as lines of runs named by their diagram style. Null when the source is no supported diagram or cannot be laid out yet.",
      }),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "mermaid",
      description: "Mermaid diagram routes.",
    }),
  )
