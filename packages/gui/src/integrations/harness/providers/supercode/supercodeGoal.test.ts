import { createServer, type IncomingMessage, type Server } from "node:http"
import type { AddressInfo } from "node:net"
import { afterEach, describe, expect, it } from "vitest"
import { createSupercodeAdapter } from "./supercodeAdapter"
import { createSupercodeTransport } from "./supercodeTransport"

type Call = { method: string; path: string; body: unknown }

let server: Server | undefined

afterEach(async () => {
  await new Promise<void>((resolve) => (server ? server.close(() => resolve()) : resolve()))
  server = undefined
})

const body = async (req: IncomingMessage) => {
  const chunks: Buffer[] = []
  for await (const chunk of req) chunks.push(chunk as Buffer)
  const text = Buffer.concat(chunks).toString()
  return text ? JSON.parse(text) : undefined
}

async function start(metadata: Record<string, unknown>) {
  const calls: Call[] = []
  const state = { metadata }
  server = createServer(async (req, res) => {
    const path = new URL(req.url ?? "/", "http://x").pathname
    const payload = await body(req)
    if (req.method !== "GET") calls.push({ method: req.method ?? "", path, body: payload })
    if (req.method === "PATCH" && payload?.metadata) state.metadata = payload.metadata
    res.setHeader("content-type", "application/json")
    if (req.method === "PATCH") return res.writeHead(204).end()
    res.end(
      JSON.stringify({
        data: {
          id: "ses_1",
          title: "t",
          projectID: "p",
          location: { directory: "/repo" },
          cost: 0,
          tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
          time: { created: 0, updated: 0 },
          metadata: state.metadata,
        },
      }),
    )
  })
  await new Promise<void>((resolve) => server!.listen(0, "127.0.0.1", resolve))
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
  const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "p" }) })
  return { calls, transport }
}

describe("supercode goal over the real client", () => {
  it("reads the goal from session metadata", async () => {
    const { transport } = await start({ goal: { text: "Ship it", status: "paused" } })
    expect(await transport.sessionGoal("ses_1")).toEqual({ text: "Ship it", status: "paused" })
  })

  it("reads no goal when metadata is absent", async () => {
    expect(await (await start({})).transport.sessionGoal("ses_1")).toBeUndefined()
  })

  it("reads no goal when the stored value is malformed", async () => {
    expect(await (await start({ goal: { text: 1 } })).transport.sessionGoal("ses_1")).toBeUndefined()
  })

  it("sets a goal keeping the other metadata, and clears it again", async () => {
    const { calls, transport } = await start({ theme: "dark" })
    const adapter = createSupercodeAdapter(transport)
    adapter.bindSession("thread", "ses_1", "/repo")
    await adapter.goal!.write("thread", "Ship it")
    expect(calls).toEqual([
      {
        method: "PATCH",
        path: "/api/session/ses_1",
        body: { metadata: { theme: "dark", goal: { text: "Ship it", status: "active" } } },
      },
    ])
    expect(await adapter.goal!.read("thread")).toEqual({ text: "Ship it", status: "active" })
    await adapter.goal!.write("thread", undefined)
    expect(calls[1]?.body).toEqual({ metadata: { theme: "dark" } })
    expect(await adapter.goal!.read("thread")).toBeUndefined()
  })

  it("refuses to write a goal before the thread has a server session, and reads none", async () => {
    const { calls, transport } = await start({})
    const adapter = createSupercodeAdapter(transport)
    await expect(adapter.goal!.write("unbound", "Ship it")).rejects.toThrow("Send a message first")
    expect(await adapter.goal!.read("unbound")).toBeUndefined()
    expect(calls).toEqual([])
  })
})
