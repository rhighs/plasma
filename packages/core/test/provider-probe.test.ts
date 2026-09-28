import { describe, expect } from "bun:test"
import { Effect, Layer } from "effect"
import { FetchHttpClient } from "effect/unstable/http"
import { Bus } from "@supercode/core/bus"
import { Credential } from "@supercode/core/credential"
import { Database } from "@supercode/core/database/database"
import { ProviderProbe } from "@supercode/core/provider/probe"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { testEffect } from "./lib/effect"

const it = testEffect(
  Layer.merge(FetchHttpClient.layer, LayerNode.compile(LayerNode.group([Credential.node, Bus.node, Database.node]))),
)

type Seen = { path: string; headers: Record<string, string> }

const serve = (respond: (req: Request) => Response) =>
  Effect.acquireRelease(
    Effect.sync(() => {
      const seen: Seen[] = []
      const server = Bun.serve({
        port: 0,
        fetch: (req) => {
          seen.push({ path: new URL(req.url).pathname, headers: Object.fromEntries(req.headers) })
          return respond(req)
        },
      })
      return { seen, baseURL: `${server.url.origin}/v1`, server }
    }),
    ({ server }) => Effect.promise(() => server.stop(true)),
  )

const compat = "@supercode/ai/providers/openai-compatible"

describe("ProviderProbe", () => {
  it.live("lists models with reported context sizes", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() =>
        Response.json({
          object: "list",
          data: [
            { id: "qwen3-coder", object: "model", context_length: 65_536 },
            { id: "alpha", object: "model" },
          ],
        }),
      )
      const res = yield* ProviderProbe.probe({ package: compat, baseURL: srv.baseURL + "/", key: "secret" })

      expect(res.ok).toBe(true)
      expect(res.status).toBe(200)
      expect(res.ms).toBeGreaterThanOrEqual(0)
      expect(res.models).toEqual([{ id: "alpha" }, { id: "qwen3-coder", context: 65_536 }])
      expect(res.error).toBeUndefined()
      expect(srv.seen[0]?.path).toBe("/v1/models")
      expect(srv.seen[0]?.headers.authorization).toBe("Bearer secret")
    }),
  )

  it.live("reports a 401 with the server's message", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => Response.json({ error: { message: "invalid api key" } }, { status: 401 }))
      const res = yield* ProviderProbe.probe({ package: compat, baseURL: srv.baseURL, key: "wrong" })

      expect(res.ok).toBe(false)
      expect(res.status).toBe(401)
      expect(res.models).toEqual([])
      expect(res.error).toContain("invalid api key")
    }),
  )

  it.live("reports a missing model list as a 404", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => new Response("Not Found", { status: 404 }))
      const res = yield* ProviderProbe.probe({
        package: "@supercode/ai/providers/openai-compatible-responses",
        baseURL: srv.baseURL,
      })

      expect(res.ok).toBe(false)
      expect(res.status).toBe(404)
      expect(res.models).toEqual([])
      expect(res.error).toContain("/models")
    }),
  )

  it.live("reports connection refused as a readable error", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => new Response(null))
      const baseURL = srv.baseURL
      yield* Effect.promise(() => srv.server.stop(true))
      const res = yield* ProviderProbe.probe({ package: compat, baseURL })

      expect(res.ok).toBe(false)
      expect(res.status).toBeUndefined()
      expect(res.models).toEqual([])
      expect(typeof res.error).toBe("string")
      expect(res.error?.length).toBeGreaterThan(0)
    }),
  )

  it.live("sends anthropic headers instead of a bearer token", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => Response.json({ data: [{ id: "claude-x" }] }))
      const res = yield* ProviderProbe.probe({
        package: "@supercode/ai/providers/anthropic-compatible",
        baseURL: srv.baseURL,
        key: "ant-key",
        headers: { "x-extra": "1" },
      })

      expect(res.ok).toBe(true)
      expect(res.models).toEqual([{ id: "claude-x" }])
      expect(srv.seen[0]?.headers["x-api-key"]).toBe("ant-key")
      expect(srv.seen[0]?.headers["anthropic-version"]).toBe("2023-06-01")
      expect(srv.seen[0]?.headers["x-extra"]).toBe("1")
      expect(srv.seen[0]?.headers.authorization).toBeUndefined()
    }),
  )

  it.live("treats an empty model list as success", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => Response.json({ data: [] }))
      const res = yield* ProviderProbe.probe({ package: compat, baseURL: srv.baseURL })

      expect(res.ok).toBe(true)
      expect(res.models).toEqual([])
    }),
  )

  it.live("rejects non-http URLs", () =>
    Effect.gen(function* () {
      const err = yield* ProviderProbe.probe({ package: compat, baseURL: "file:///etc/passwd" }).pipe(Effect.flip)
      expect(err._tag).toBe("ProviderProbe.InvalidURLError")
      const bad = yield* ProviderProbe.probe({ package: compat, baseURL: "not a url" }).pipe(Effect.flip)
      expect(bad._tag).toBe("ProviderProbe.InvalidURLError")
    }),
  )

  it.live("strips control characters from remote error text", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => new Response("bad\u001b[31m key\u0007\u009b\nline\ttab", { status: 403 }))
      const res = yield* ProviderProbe.probe({ package: compat, baseURL: srv.baseURL })

      expect(res.status).toBe(403)
      expect(res.error).toContain("bad[31m key\nline\ttab")
      expect(res.error).not.toMatch(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/)
    }),
  )

  it.live("does not store the probed key", () =>
    Effect.gen(function* () {
      const srv = yield* serve(() => Response.json({ data: [] }))
      yield* ProviderProbe.probe({ package: compat, baseURL: srv.baseURL, key: "probe-only-key" })
      const creds = yield* Credential.Service.use((svc) => svc.all())

      expect(JSON.stringify(creds)).not.toContain("probe-only-key")
    }),
  )
})
