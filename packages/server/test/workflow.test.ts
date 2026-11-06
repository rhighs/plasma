import { expect } from "bun:test"
import { Plasma } from "@plasma/client"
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
    const api = Plasma.make({
      baseUrl: "http://plasma.local",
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
    const invalid = yield* Effect.promise(() => handler(new Request("http://plasma.local/api/workflow?limit=0")))
    expect(invalid.status).toBe(400)
  }),
)

it.live("refuses to skip a step that is not a running agent", () =>
  Effect.gen(function* () {
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const request = (path: string, init?: RequestInit) =>
      Effect.promise(() => handler(new Request(`http://plasma.local${path}`, init)))
    const api = Plasma.make({
      baseUrl: "http://plasma.local",
      fetch: Object.assign((input: string | URL | Request, init?: RequestInit) => handler(new Request(input, init)), {
        preconnect: fetch.preconnect,
      }),
    })
    const run = yield* Effect.promise(async () => {
      const session = await api.session.create({ title: "skip" })
      return api.workflow.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "skip", description: "skip test", phases: [{ title: "Only" }] }\nreturn 1`,
      })
    })
    const notAgent = yield* request(`/api/workflow/${run.id}/step/phase%231/skip`, { method: "POST" })
    expect(notAgent.status).toBe(409)
    const missing = yield* request(`/api/workflow/wfr_missing/step/x/skip`, { method: "POST" })
    expect(missing.status).toBe(404)
  }),
)
