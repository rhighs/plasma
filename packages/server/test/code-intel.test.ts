import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdirScoped } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"

const lspServer = path.join(import.meta.dir, "..", "..", "core", "test", "fixture", "lsp-server.ts")

const call = async (
  server: { base: string; headers: Record<string, string> },
  directory: string,
  pathname: string,
  opts: { method?: string; query?: Record<string, string>; body?: unknown } = {},
) => {
  const url = new URL(pathname, server.base)
  url.searchParams.set("location[directory]", directory)
  Object.entries(opts.query ?? {}).forEach(([k, v]) => url.searchParams.set(k, v))
  const res = await fetch(url, {
    method: opts.method ?? "GET",
    headers: { ...server.headers, ...(opts.body ? { "content-type": "application/json" } : {}) },
    body: opts.body ? JSON.stringify(opts.body) : undefined,
  })
  return { status: res.status, body: await res.json() }
}

it.live(
  "serves language server navigation with capabilities, unsaved buffers, stale conflicts and labelled fallback",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const project = path.join(tmp.path, "project")
      const file = path.join(project, "a.ts")
      const other = path.join(project, "b.py")
      yield* Effect.promise(async () => {
        await fs.mkdir(path.join(project, ".git"), { recursive: true })
        await fs.writeFile(file, "const foo = 1\nfoo\n")
        await fs.writeFile(other, "foo = 1\nfoo\n")
        await fs.writeFile(
          path.join(project, "supercode.json"),
          JSON.stringify({ lsp: { fake: { command: [process.execPath, lspServer, "full"], extensions: [".ts"] } } }),
        )
      })
      const server = yield* startServer(path.join(tmp.path, "config"))
      const query = (body: object) =>
        Effect.promise(() => call(server, project, "/api/lsp/query", { method: "POST", body }))

      const caps = yield* Effect.promise(() =>
        call(server, project, "/api/lsp/capabilities", { query: { file: "a.ts" } }),
      )
      expect(caps.status).toBe(200)
      expect(caps.body.data).toEqual({ server: "fake", definition: true, references: true, symbols: true })
      const none = yield* Effect.promise(() => call(server, project, "/api/lsp/capabilities", { query: { file } }))
      expect(none.body.data.server).toBe("fake")
      const py = yield* Effect.promise(() => call(server, project, "/api/lsp/capabilities", { query: { file: other } }))
      expect(py.body.data).toEqual({ definition: false, references: false, symbols: false })

      const def = yield* query({ op: "definition", file: "a.ts", line: 2, character: 1 })
      expect(def.status).toBe(200)
      expect(def.body.data).toMatchObject({
        backend: "lsp",
        semantic: true,
        server: "fake",
        items: [{ path: file, line: 1, character: 7 }],
      })

      const buf = yield* query({ op: "references", file: "a.ts", line: 1, character: 7, text: "const foo = 2\nfoo\n" })
      expect(buf.body.data.revision).not.toBe(def.body.data.revision)

      const stale = yield* query({
        op: "definition",
        file: "a.ts",
        line: 2,
        character: 1,
        revision: "0000000000000000",
      })
      expect(stale.status).toBe(409)
      expect(stale.body._tag).toBe("ConflictError")

      const fallback = yield* query({ op: "references", file: "b.py", line: 2, character: 1 })
      expect(fallback.body.data).toMatchObject({ backend: "text", semantic: false })
      expect(fallback.body.data.reason).toContain("No language server configured")
      const hits = fallback.body.data.items.filter((item: { path: string }) => item.path === other)
      expect(hits.map((item: { line: number }) => item.line)).toEqual([1, 2])

      const missing = yield* query({ op: "definition", file: "gone.ts", line: 1, character: 1 })
      expect(missing.status).toBe(404)

      const outside = path.join(tmp.path, "outside.ts")
      yield* Effect.promise(() => fs.writeFile(outside, "const secret = 1\n"))
      const external = yield* query({ op: "symbols", file: outside, line: 1, character: 1 })
      expect(external.status).toBe(404)
      expect(JSON.stringify(external.body)).not.toContain("secret = 1")
      const traversal = yield* query({ op: "symbols", file: "../outside.ts", line: 1, character: 1 })
      expect(traversal.status).toBe(404)
      const extCaps = yield* Effect.promise(() =>
        call(server, project, "/api/lsp/capabilities", { query: { file: outside } }),
      )
      expect(extCaps.body.data).toEqual({ definition: false, references: false, symbols: false })
    }),
  15_000,
)

it.live(
  "serves generated wiki pages read-only by path and refuses escapes",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const project = path.join(tmp.path, "project")
      yield* Effect.promise(async () => {
        await fs.mkdir(path.join(project, ".git"), { recursive: true })
        await fs.mkdir(path.join(project, ".superwiki", "pages"), { recursive: true })
        await fs.writeFile(path.join(project, ".superwiki", "pages", "core.md"), "# Core\n")
        await fs.writeFile(path.join(project, "secret.md"), "secret")
      })
      const server = yield* startServer(path.join(tmp.path, "config"))
      const list = yield* Effect.promise(() => call(server, project, "/api/wiki"))
      expect(list.body.data.pages.map((page: { path: string }) => page.path)).toEqual(["pages/core.md"])
      const page = yield* Effect.promise(() =>
        call(server, project, "/api/wiki/page", { query: { path: "pages/core.md" } }),
      )
      expect(page.body.data).toMatchObject({ path: "pages/core.md", content: "# Core\n" })
      const escape = yield* Effect.promise(() =>
        call(server, project, "/api/wiki/page", { query: { path: "../secret.md" } }),
      )
      expect(escape.status).toBe(400)
      const missing = yield* Effect.promise(() => call(server, project, "/api/wiki/page", { query: { path: "x.md" } }))
      expect(missing.status).toBe(404)
      const write = yield* Effect.promise(() => call(server, project, "/api/wiki/page", { method: "POST", body: {} }))
      expect(write.status).toBeGreaterThanOrEqual(404)
    }),
  15_000,
)

it.live(
  "relays a client code view acknowledgement onto the public event stream",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const project = path.join(tmp.path, "project")
      yield* Effect.promise(() => fs.mkdir(path.join(project, ".git"), { recursive: true }))
      const server = yield* startServer(path.join(tmp.path, "config"))
      yield* Effect.promise(async () => {
        const events = await fetch(
          new URL(`/api/event?location[directory]=${encodeURIComponent(project)}`, server.base),
          {
            headers: server.headers,
          },
        )
        const reader = events.body!.getReader()
        const decoder = new TextDecoder()
        const acked = (async () => {
          let pending = ""
          for (;;) {
            const chunk = await reader.read()
            if (chunk.done) throw new Error("event stream closed")
            pending += decoder.decode(chunk.value, { stream: true })
            const match = /data: (\{[^\n]*"codeview\.acked"[^\n]*\})/.exec(pending)
            if (match) return JSON.parse(match[1])
          }
        })()
        await Bun.sleep(100)
        const res = await call(server, project, "/api/codeview/ack", {
          method: "POST",
          body: { commandID: "cv_1", outcome: "deferred", reason: "user is typing" },
        })
        expect(res.status).toBe(200)
        expect(res.body.data).toEqual({ commandID: "cv_1" })
        const event = await Promise.race([acked, Bun.sleep(5000).then(() => undefined)])
        await reader.cancel()
        expect(event).toMatchObject({
          type: "codeview.acked",
          data: { commandID: "cv_1", outcome: "deferred", reason: "user is typing" },
        })
      })
    }),
  20_000,
)
