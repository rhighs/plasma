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
})
