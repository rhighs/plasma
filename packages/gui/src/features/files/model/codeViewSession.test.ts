import { createServer, type ServerResponse } from "node:http"
import { expect, it } from "vitest"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { startCodeViewSession } from "./codeViewSession"

const command = (directory: string, commandID: string, path: string, revision: string) => ({
  id: `evt_${commandID}`,
  created: 0,
  type: "codeview.command",
  location: { directory },
  data: {
    commandID,
    sessionID: "ses_1",
    reason: "why",
    ops: [{ action: "open", anchor: { path, line: 2, revision } }],
  },
})

it("receives agent commands over the event stream, applies them for the open project and acknowledges the server", async () => {
  const streams: ServerResponse[] = []
  const acks: { url: string; body: unknown }[] = []
  const server = createServer((request, response) => {
    if (request.url?.startsWith("/api/event")) {
      response.writeHead(200, { "content-type": "text/event-stream" })
      streams.push(response)
      return
    }
    const chunks: Buffer[] = []
    request.on("data", (chunk: Buffer) => chunks.push(chunk))
    request.on("end", () => {
      acks.push({ url: decodeURIComponent(request.url ?? ""), body: JSON.parse(Buffer.concat(chunks).toString()) })
      response.setHeader("content-type", "application/json")
      response.end(JSON.stringify({ location: { directory: "/proj" }, data: { commandID: "x" } }))
    })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  const abort = new AbortController()
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })
    const opened: string[] = []
    const controller = startCodeViewSession({
      transport,
      directory: "/proj",
      signal: abort.signal,
      retryMs: 10,
      deps: {
        delayMs: 0,
        readRevision: async (path) => (path === "/proj/a.ts" ? "rev-a" : undefined),
        isDirty: () => false,
        isTyping: () => false,
        layout: () => ({ paths: [] }),
        open: (op) => void opened.push(op.anchor.path),
        activate: () => {},
        close: () => {},
      },
    })
    const waitFor = async (cond: () => boolean) => {
      for (let i = 0; i < 200 && !cond(); i++) await new Promise((resolve) => setTimeout(resolve, 10))
      expect(cond()).toBe(true)
    }
    await waitFor(() => streams.length === 1)
    const send = (event: object) => streams[0]?.write(`data: ${JSON.stringify(event)}\n\n`)

    send(command("/elsewhere", "c0", "/proj/a.ts", "rev-a"))
    send(command("/proj", "c1", "/proj/a.ts", "rev-a"))
    send(command("/proj", "c2", "/proj/gone.ts", "rev-x"))
    await waitFor(() => acks.length === 2)

    expect(opened).toEqual(["/proj/a.ts"])
    expect(acks.map((ack) => ack.body)).toEqual([
      { commandID: "c1", outcome: "applied" },
      { commandID: "c2", outcome: "rejected", reason: "/proj/gone.ts changed since the agent read it" },
    ])
    expect(acks[0]?.url).toContain("/api/codeview/ack")
    expect(acks[0]?.url).toContain("location[directory]=/proj")
    expect(controller.getState()).toMatchObject({ shown: "/proj/a.ts", reason: "why", canRestore: true })

    streams[0]?.end()
    await waitFor(() => streams.length === 2)
    controller.setPinned(true)
    streams[1]?.write(`data: ${JSON.stringify(command("/proj", "c3", "/proj/a.ts", "rev-a"))}\n\n`)
    await waitFor(() => acks.length === 3)
    expect(acks[2]?.body).toEqual({ commandID: "c3", outcome: "deferred", reason: "The code panel is pinned" })
  } finally {
    abort.abort()
    streams.forEach((stream) => stream.end())
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})
