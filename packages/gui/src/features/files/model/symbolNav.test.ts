import { createServer, type IncomingMessage } from "node:http"
import { describe, expect, it } from "vitest"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { createNavHistory, resolveSymbol, symbolEmptyMessage, type SymbolQuery, type SymbolRequest } from "./symbolNav"

const req: SymbolRequest = { op: "definition", file: "/p/a.ts", line: 2, column: 1, text: "const foo = 1\nfoo\n" }

const ok = (items: { path: string; line: number; character: number; text?: string }[], extra = {}) =>
  ({ backend: "lsp", semantic: true, server: "ts", revision: "r1", items, ...extra }) as Awaited<
    ReturnType<SymbolQuery>
  >

describe("resolveSymbol", () => {
  it("jumps on a single semantic definition and sends the unsaved buffer with 1-based positions", async () => {
    const seen: unknown[] = []
    const out = await resolveSymbol(
      async (input) => {
        seen.push(input)
        return ok([{ path: "/p/a.ts", line: 1, character: 7 }])
      },
      req,
      new AbortController().signal,
    )
    expect(out).toEqual({ kind: "jump", item: { path: "/p/a.ts", line: 1, column: 7 }, server: "ts" })
    expect(seen).toEqual([{ op: "definition", file: "/p/a.ts", line: 2, character: 1, text: req.text }])
  })

  it("lists several definitions and every reference instead of jumping", async () => {
    const two = [
      { path: "/p/a.ts", line: 1, character: 7 },
      { path: "/p/b.ts", line: 3, character: 1, text: "foo()" },
    ]
    const defs = await resolveSymbol(async () => ok(two), req, new AbortController().signal)
    expect(defs).toMatchObject({ kind: "list", op: "definition", semantic: true })
    const refs = await resolveSymbol(
      async () => ok([two[0]!]),
      { ...req, op: "references" },
      new AbortController().signal,
    )
    expect(refs).toMatchObject({ kind: "list", op: "references", items: [{ path: "/p/a.ts", line: 1, column: 7 }] })
  })

  it("never jumps on text matches and labels them as not semantic", async () => {
    const out = await resolveSymbol(
      async () =>
        ok([{ path: "/p/a.ts", line: 1, character: 7, text: "const foo = 1" }], {
          backend: "text",
          semantic: false,
          server: undefined,
          reason: "No language server configured for .py",
        }),
      req,
      new AbortController().signal,
    )
    expect(out).toMatchObject({ kind: "list", semantic: false, reason: "No language server configured for .py" })
    const empty = await resolveSymbol(
      async () => ok([], { backend: "text", semantic: false, reason: "no identifier at position" }),
      req,
      new AbortController().signal,
    )
    expect(empty).toMatchObject({ kind: "empty", semantic: false })
    if (empty.kind === "empty") expect(symbolEmptyMessage(empty)).toContain("no identifier at position")
  })

  it("reports a conflict and an aborted lookup as stale, other failures as errors", async () => {
    const conflict = await resolveSymbol(
      () => Promise.reject({ _tag: "ConflictError", message: "changed" }),
      req,
      new AbortController().signal,
    )
    expect(conflict).toEqual({ kind: "stale" })

    const ctl = new AbortController()
    const aborted = await resolveSymbol(
      async () => {
        ctl.abort()
        return ok([{ path: "/p/a.ts", line: 1, character: 7 }])
      },
      req,
      ctl.signal,
    )
    expect(aborted).toEqual({ kind: "stale" })

    const failed = await resolveSymbol(
      () => Promise.reject(new Error("No Supercode server is connected")),
      req,
      new AbortController().signal,
    )
    expect(failed).toEqual({ kind: "error", message: "No Supercode server is connected" })
  })
})

describe("nav history", () => {
  it("walks back and forward through jumps and drops forward entries on a new jump", () => {
    const h = createNavHistory()
    const a = { path: "/a", line: 1, column: 1 }
    const b = { path: "/b", line: 5, column: 2 }
    const c = { path: "/c", line: 9, column: 3 }
    h.push(a)
    h.push(b)
    expect(h.back(c)).toEqual(b)
    expect(h.back(b)).toEqual(a)
    expect(h.back(a)).toBeUndefined()
    expect(h.forward(a)).toEqual(b)
    h.push(c)
    expect(h.forward(c)).toBeUndefined()
  })

  it("ignores a repeated origin", () => {
    const h = createNavHistory()
    const a = { path: "/a", line: 1, column: 1 }
    h.push(a)
    h.push(a)
    expect(h.back({ path: "/z", line: 1, column: 1 })).toEqual(a)
    expect(h.back(a)).toBeUndefined()
  })
})

describe("server round trip", () => {
  it("posts the buffer to the location-scoped lsp route and maps the answer", async () => {
    const bodies: { url: string; body: string }[] = []
    const server = createServer((request: IncomingMessage, response) => {
      const chunks: Buffer[] = []
      request.on("data", (chunk: Buffer) => chunks.push(chunk))
      request.on("end", () => {
        const body = Buffer.concat(chunks).toString()
        bodies.push({ url: decodeURIComponent(request.url ?? ""), body })
        response.setHeader("content-type", "application/json")
        if (body.includes("stale")) {
          response.statusCode = 409
          response.end(JSON.stringify({ _tag: "ConflictError", message: "changed since revision" }))
          return
        }
        response.end(
          JSON.stringify({
            location: { directory: "/p" },
            data: {
              backend: "lsp",
              semantic: true,
              server: "ts",
              revision: "abc",
              items: [{ path: "/p/a.ts", line: 1, character: 7 }],
            },
          }),
        )
      })
    })
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
    try {
      const address = server.address()
      if (!address || typeof address === "string") throw new Error("No HTTP port")
      const transport = createSupercodeTransport({
        resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
      })
      const query: SymbolQuery = (input, signal) => transport.lspQuery("/p", input, signal)
      const out = await resolveSymbol(query, req, new AbortController().signal)
      expect(out).toMatchObject({ kind: "jump", item: { path: "/p/a.ts", line: 1, column: 7 } })
      expect(bodies[0]?.url).toContain("/api/lsp/query")
      expect(bodies[0]?.url).toContain("location[directory]=/p")
      expect(JSON.parse(bodies[0]?.body ?? "{}")).toMatchObject({
        op: "definition",
        file: "/p/a.ts",
        line: 2,
        character: 1,
      })

      const stale = await resolveSymbol(query, { ...req, text: "stale" }, new AbortController().signal)
      expect(stale).toEqual({ kind: "stale" })
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()))
    }
  })
})
