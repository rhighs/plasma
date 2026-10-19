import { createServer } from "node:http"
import { describe, expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"

const info = (id: string, parentID?: string) => ({
  id,
  ...(parentID ? { parentID } : {}),
  title: id,
  time: { created: 1, updated: 2 },
})

const kids: Record<string, ReturnType<typeof info>[]> = {
  root: [info("a", "root"), info("b", "root")],
  a: [info("c", "a")],
}

describe("Supercode worker snapshot HTTP contract", () => {
  it("walks the child sessions, reports running and approvals, and maps an unknown root to null", async () => {
    const urls: string[] = []
    const server = createServer((req, res) => {
      const url = new URL(req.url ?? "", "http://x")
      urls.push(url.pathname + url.search)
      res.setHeader("content-type", "application/json")
      if (url.pathname === "/api/session/active") return void res.end(JSON.stringify({ data: { c: {} } }))
      if (url.pathname === "/api/permission/request")
        return void res.end(JSON.stringify({ data: [{ sessionID: "b" }, { sessionID: "b" }] }))
      if (url.pathname === "/api/session/gone") {
        res.statusCode = 404
        return void res.end(JSON.stringify({ _tag: "SessionNotFoundError", sessionID: "gone" }))
      }
      if (url.pathname === "/api/session/root") return void res.end(JSON.stringify({ data: info("root") }))
      if (url.pathname === "/api/session") {
        const parent = url.searchParams.get("parentID") ?? ""
        return void res.end(JSON.stringify({ data: kids[parent] ?? [], cursor: {} }))
      }
      res.statusCode = 500
      res.end("{}")
    })
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
    try {
      const address = server.address()
      if (!address || typeof address === "string") throw new Error("No HTTP port")
      const transport = createSupercodeTransport({
        resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
      })
      const snap = await transport.workerSnapshot("root")
      expect(snap?.sources.map((src) => [src.id, src.parentID])).toEqual([
        ["root", undefined],
        ["a", "root"],
        ["b", "root"],
        ["c", "a"],
      ])
      expect(snap?.running).toEqual(["c"])
      expect(snap?.approvals).toEqual(["b"])
      expect(await transport.workerSnapshot("gone")).toBeNull()
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()))
    }
  })

  it("reads a child transcript, posts the viewed idle time and maps an unknown session to null", async () => {
    const calls: { method: string; path: string; body: string }[] = []
    const server = createServer((req, res) => {
      const url = new URL(req.url ?? "", "http://x")
      let body = ""
      req.on("data", (chunk) => (body += chunk))
      req.on("end", () => {
        calls.push({ method: req.method ?? "", path: url.pathname, body })
        res.setHeader("content-type", "application/json")
        if (url.pathname === "/api/session/gone" || url.pathname === "/api/session/gone/message") {
          res.statusCode = 404
          return void res.end(JSON.stringify({ _tag: "SessionNotFoundError", sessionID: "gone" }))
        }
        if (url.pathname === "/api/session/kid/view") {
          res.statusCode = 204
          return void res.end()
        }
        if (url.pathname === "/api/session/kid") return void res.end(JSON.stringify({ data: info("kid", "root") }))
        if (url.pathname === "/api/session/kid/message") {
          const type = url.searchParams.get("type")
          const msg = { id: `msg_${type}`, type, text: `${type} text`, time: { created: type === "user" ? 1 : 2 } }
          return void res.end(JSON.stringify({ data: [msg], cursor: {} }))
        }
        res.statusCode = 500
        res.end("{}")
      })
    })
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
    try {
      const address = server.address()
      if (!address || typeof address === "string") throw new Error("No HTTP port")
      const transport = createSupercodeTransport({
        resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
      })
      const res = await transport.workerTranscript("kid")
      expect(res?.messages.map((msg) => msg.type)).toEqual(["user", "assistant"])
      await transport.markViewed("kid", 42)
      const view = calls.find((call) => call.path === "/api/session/kid/view")
      expect(view?.method).toBe("POST")
      expect(JSON.parse(view?.body ?? "{}")).toEqual({ idle: 42 })
      expect(await transport.workerTranscript("gone")).toBeNull()
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()))
    }
  })
})
