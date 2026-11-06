import { renderMermaid } from "@plasma/merman/render"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"

export const MermaidHandler = HttpApiBuilder.group(Api, "server.mermaid", (handlers) =>
  handlers.handle("mermaid.render", (ctx) =>
    Effect.sync(() => ({ data: renderMermaid(ctx.payload.source, ctx.payload.width) ?? null })),
  ),
)
