import { expect } from "bun:test"
import { Session } from "@supercode/schema/session"
import { Effect, Schema } from "effect"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

const SessionResponse = Schema.Struct({ data: Schema.toEncoded(Session.Info) })

it.live("retry now reports whether a step was waiting out retry backoff", () =>
  Effect.gen(function* () {
    const handler = yield* ServerFetch.make({
      app: { version: "test" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const request = (path: string, body?: unknown) =>
      Effect.promise(async () => {
        const response = await handler(
          new Request(`http://supercode.local${path}`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: body === undefined ? undefined : JSON.stringify(body),
          }),
        )
        return { status: response.status, body: await response.json() }
      })

    const created = Schema.decodeUnknownSync(SessionResponse)((yield* request("/api/session", {})).body)
    expect(yield* request(`/api/session/${created.data.id}/retry`)).toEqual({ status: 200, body: { retried: false } })
    expect((yield* request("/api/session/ses_missing/retry")).status).toBe(404)
  }).pipe(Effect.scoped),
)
