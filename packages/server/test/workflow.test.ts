import { expect } from "bun:test"
import { Supercode } from "@supercode/client"
import { Effect } from "effect"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

it.live("lists recent runs across sessions, newest first, capped by limit", () =>
  Effect.gen(function* () {
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const api = Supercode.make({
      baseUrl: "http://supercode.local",
      fetch: Object.assign((input: string | URL | Request, init?: RequestInit) => handler(new Request(input, init)), {
        preconnect: fetch.preconnect,
      }),
    })
    yield* Effect.promise(async () => {
      const first = await api.session.create({ title: "first" })
      const second = await api.session.create({ title: "second" })
      const script = `export default async () => "ok"`
      const a = await api.workflow.start({ sessionID: first.id, workflow: "dynamic", script })
      // Distinct millisecond timestamps so newest-first ordering is deterministic.
      await Bun.sleep(10)
      const b = await api.workflow.start({ sessionID: second.id, workflow: "dynamic", script })

      expect((await api.workflow.recent()).map((run) => run.id)).toEqual([b.id, a.id])
      expect((await api.workflow.recent({ sessionID: first.id })).map((run) => run.id)).toEqual([a.id])
      expect((await api.workflow.recent({ limit: 1 })).map((run) => run.id)).toEqual([b.id])
    })
    const invalid = yield* Effect.promise(() => handler(new Request("http://supercode.local/api/workflow?limit=0")))
    expect(invalid.status).toBe(400)
  }),
)
