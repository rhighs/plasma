import { createServer, type IncomingMessage, type ServerResponse } from "node:http"
import { expect, it } from "vitest"
import { classify, deliver } from "../../../../features/conversations/model/conversationOutbox"
import { createSupercodeTransport } from "./supercodeTransport"

async function withServer(
  handler: (req: IncomingMessage, res: ServerResponse, body: string) => void,
  run: (url: string) => Promise<void>,
) {
  const server = createServer((req, res) => {
    let body = ""
    req.on("data", (chunk) => (body += chunk))
    req.on("end", () => handler(req, res, body))
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    await run(`http://127.0.0.1:${address.port}`)
  } finally {
    server.closeAllConnections()
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
}

const post = { id: "chp_a", channelID: "chn_1", seq: 1, from: "user", text: "hi", mentions: [], time: { created: 1 } }

it("posts with the client-chosen id and classifies server and transport outcomes", async () => {
  const bodies: unknown[] = []
  let mode: "ok" | "refused" | "crash" | "drop" = "ok"
  await withServer(
    (req, res, body) => {
      if (req.method !== "POST") return res.end()
      bodies.push(JSON.parse(body))
      if (mode === "drop") return req.socket.destroy()
      res.setHeader("content-type", "application/json")
      if (mode === "refused") {
        res.statusCode = 400
        return res.end(JSON.stringify({ _tag: "InvalidRequestError", message: "#plans is archived." }))
      }
      if (mode === "crash") {
        res.statusCode = 500
        return res.end("oops")
      }
      res.end(JSON.stringify({ post, pushed: 0 }))
    },
    async (url) => {
      const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "fixture" }) })
      const intent = {
        id: "chp_a",
        sessionID: "ses_1",
        channelID: "chn_1",
        text: "hi",
        replyTo: "chp_0",
        state: "sending" as const,
      }

      expect(await deliver(transport.conversations, intent)).toEqual({ kind: "known", post })
      expect(bodies[0]).toEqual({ id: "chp_a", text: "hi", replyTo: "chp_0" })

      mode = "refused"
      expect(await deliver(transport.conversations, intent)).toEqual({ kind: "refused", error: "#plans is archived." })

      mode = "crash"
      expect(await deliver(transport.conversations, intent)).toEqual({ kind: "unknown" })

      mode = "drop"
      expect(await deliver(transport.conversations, intent)).toEqual({ kind: "unknown" })
      expect(bodies.every((b) => (b as { id: string }).id === "chp_a")).toBe(true)
    },
  )
})

it("reads channel posts without a cursor side effect and marks read only through an explicit call", async () => {
  const requests: string[] = []
  await withServer(
    (req, res) => {
      requests.push(`${req.method} ${decodeURIComponent(req.url ?? "")}`)
      res.setHeader("content-type", "application/json")
      res.end(JSON.stringify({ data: [post] }))
    },
    async (url) => {
      const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "fixture" }) })
      await transport.conversations.posts({ sessionID: "ses_1", channelID: "chn_1", last: 50 })
      expect(requests).toEqual(["GET /api/session/ses_1/channel/chn_1/post?last=50"])
      await transport.conversations.markRead({ sessionID: "ses_1", channelID: "chn_1" })
      expect(requests[1]).toBe("GET /api/session/ses_1/channel/chn_1/post")
    },
  )
})

it("does not treat an unrelated error as a refusal", () => {
  expect(classify(new TypeError("fetch failed"))).toEqual({ kind: "unknown" })
})
