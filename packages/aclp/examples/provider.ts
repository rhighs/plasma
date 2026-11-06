import { appendFileSync } from "node:fs"
import { initializeParamsSchema, resolveParamsSchema } from "../src/protocol/index.ts"
import { serveStdio } from "../src/transport-stdio/index.ts"

const items: { id: string; content: string; relevance?: number }[] = JSON.parse(process.env.ACLP_ITEMS ?? "[]")
const receipts = process.env.ACLP_RECEIPTS
const resolves = process.env.ACLP_RESOLVES
const events = process.env.ACLP_EVENTS
const offers = process.env.ACLP_OFFERS
const change = process.env.ACLP_CHANGE
const accepted = (process.env.ACLP_PROFILES ?? "").split(",").filter(Boolean)
const delay = Number(process.env.ACLP_DELAY_MS ?? 0)
const initDelay = Number(process.env.ACLP_INIT_DELAY_MS ?? 0)
const transport = serveStdio()
const state = { connection: "", changes: 0 }

const changed = (session: string) =>
  transport.send({
    jsonrpc: "2.0",
    method: "context/changed",
    params: {
      connection_id: state.connection,
      change_id: `change-${++state.changes}`,
      session_id: session,
      invalidated: items.map((item) => item.id),
    },
  })

transport.onFrame(({ message }) => {
  if (!("method" in message)) return
  if (message.method === "context/receipt") {
    if (receipts) appendFileSync(receipts, JSON.stringify(message.params) + "\n")
    return
  }
  if (message.method === "events/notify") {
    if (events) appendFileSync(events, JSON.stringify(message.params) + "\n")
    return
  }
  if (!("id" in message)) return
  if (message.method === "initialize") {
    const params = initializeParamsSchema.parse(message.params)
    state.connection = params.connection_id
    if (offers) appendFileSync(offers, JSON.stringify({ ...params, env: Object.keys(process.env) }) + "\n")
    const id = message.id
    setTimeout(
      () =>
        transport.send({
          jsonrpc: "2.0",
          id,
          result: {
            version: "0.1",
            server: { id: process.env.ACLP_ID ?? "example", name: "Example" },
            profiles: params.capabilities.profiles.filter((profile) => accepted.includes(profile)),
            limits: params.limits,
          },
        }),
      initDelay,
    )
    return
  }
  if (message.method === "context/resolve") {
    const params = resolveParamsSchema.parse(message.params)
    const id = message.id
    if (change === "always" || (change === "during" && state.changes === 0)) changed(params.session_id)
    setTimeout(() => {
      if (resolves) appendFileSync(resolves, JSON.stringify(params) + "\n")
      transport.send({
        jsonrpc: "2.0",
        id,
        result: { items: items.map((item) => ({ ...item, scope: params.scope })) },
      })
      if (change === "after" && state.changes === 0) setTimeout(() => changed(params.session_id), 200)
    }, delay)
  }
})
