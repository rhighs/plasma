import { expect } from "bun:test"
import { Session } from "@supercode/schema/session"
import { Effect, Schema } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

const SessionResponse = Schema.Struct({ data: Schema.toEncoded(Session.Info) })

it.live("context breakdown needs a model to size the next request", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-context-breakdown-")))
    const handler = yield* ServerFetch.make({
      app: { version: "test" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const request = (path: string, method: string, body?: unknown) =>
      Effect.promise(async () => {
        const response = await handler(
          new Request(`http://supercode.local${path}`, {
            method,
            headers: { "content-type": "application/json" },
            body: body === undefined ? undefined : JSON.stringify(body),
          }),
        )
        return { status: response.status, body: (await response.json()) as Record<string, unknown> }
      })

    const created = Schema.decodeUnknownSync(SessionResponse)(
      (yield* request("/api/session", "POST", { location: { directory: tmp.path } })).body,
    )
    const breakdown = yield* request(`/api/session/${created.data.id}/context/breakdown`, "GET")
    expect(breakdown.status).toBe(503)
    expect(breakdown.body).toMatchObject({ service: "context breakdown" })
    expect((yield* request("/api/session/ses_missing/context/breakdown", "GET")).status).toBe(404)
  }).pipe(Effect.scoped),
)
