import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"

const post = (base: string, headers: Record<string, string>, body: unknown) =>
  Effect.promise(() =>
    fetch(new URL("/api/experimental/provider/probe", base), {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify(body),
    }),
  )

it.live("probes a provider endpoint and rejects non-http URLs", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-provider-probe-")))
    const upstream = yield* Effect.acquireRelease(
      Effect.sync(() => Bun.serve({ port: 0, fetch: () => Response.json({ data: [{ id: "m", context_length: 8 }] }) })),
      (srv) => Effect.promise(() => srv.stop(true)),
    )
    const server = yield* startServer(tmp.path)
    const pkg = "@supercode/ai/providers/openai-compatible"

    const ok = yield* post(server.base, server.headers, {
      package: pkg,
      baseURL: `${upstream.url.origin}/v1`,
      key: "k",
    })
    expect(ok.status).toBe(200)
    expect(yield* Effect.promise(() => ok.json())).toMatchObject({
      ok: true,
      status: 200,
      models: [{ id: "m", context: 8 }],
    })

    const bad = yield* post(server.base, server.headers, { package: pkg, baseURL: "file:///etc/passwd" })
    expect(bad.status).toBe(400)
  }),
)
