import { initializeParamsSchema, resolveParamsSchema } from "../src/protocol/index.ts"
import { serveStdio } from "../src/transport-stdio/index.ts"

const items: { id: string; content: string; relevance?: number }[] = JSON.parse(process.env.CSP_ITEMS ?? "[]")
const transport = serveStdio()

transport.onFrame(({ message }) => {
  if (!("method" in message) || !("id" in message)) return
  if (message.method === "initialize") {
    const params = initializeParamsSchema.parse(message.params)
    transport.send({
      jsonrpc: "2.0",
      id: message.id,
      result: {
        version: "0.1",
        server: { id: process.env.CSP_ID ?? "example", name: "Example" },
        accepted: {
          events: params.grants.events,
          input_fields: params.grants.input_fields,
          scopes: params.grants.scopes,
          boundaries: ["model.before_request"],
          profiles: [],
        },
        limits: params.limits,
      },
    })
    return
  }
  if (message.method === "context/resolve") {
    const params = resolveParamsSchema.parse(message.params)
    transport.send({
      jsonrpc: "2.0",
      id: message.id,
      result: { items: items.map((item) => ({ ...item, revision: 1, scope: params.scope })) },
    })
  }
})
