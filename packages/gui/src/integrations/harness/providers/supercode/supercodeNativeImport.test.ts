import { createServer, type IncomingMessage, type ServerResponse } from "node:http"
import { expect, it } from "vitest"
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

it("previews and imports through the server routes and surfaces a rejected transcript", async () => {
  const seen: { path: string; body: unknown }[] = []
  await withServer(
    (req, res, body) => {
      res.setHeader("content-type", "application/json")
      seen.push({ path: req.url ?? "", body: body ? JSON.parse(body) : undefined })
      if (req.url?.endsWith("/native/preview")) {
        const { source } = JSON.parse(body) as { source: string }
        if (source === "codex") {
          res.statusCode = 400
          return res.end(JSON.stringify({ _tag: "InvalidRequestError", message: "No codex conversation found" }))
        }
        return res.end(
          JSON.stringify({
            data: {
              source,
              sourceID: "c-1",
              messages: 2,
              bytes: 9,
              omitted: { tools: 0, attachments: 0 },
              capabilities: { nativeResume: false, contextHandoff: true },
            },
          }),
        )
      }
      res.end(JSON.stringify({ data: { session: { id: "ses_native_x" }, deduped: true } }))
    },
    async (url) => {
      const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "fixture" }) })
      const preview = await transport.nativePreview({ source: "claude", content: "{}" })
      expect(preview).toMatchObject({ sourceID: "c-1", capabilities: { nativeResume: false } })
      await expect(transport.nativePreview({ source: "codex", content: "{}" })).rejects.toThrow()
      const imported = await transport.nativeImport({ source: "claude", content: "{}", directory: "/repo" })
      expect(imported).toEqual({ session: { id: "ses_native_x" }, deduped: true })
      expect(seen.map((entry) => entry.path)).toEqual([
        "/api/experimental/session/import/native/preview",
        "/api/experimental/session/import/native/preview",
        "/api/experimental/session/import/native",
      ])
      expect(seen[2]!.body).toEqual({ source: "claude", content: "{}", location: { directory: "/repo" } })
    },
  )
})
