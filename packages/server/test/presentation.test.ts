import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

type Descriptor = { id: string; version: number; revision: number; actions: unknown[]; card: { status: string } }
type Outcome = { status: string; reason?: string; duplicate: boolean; revision: number }

it.live("serves a replayable descriptor and records one outcome per client key", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-presentation-api-")))
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const call = <T>(method: string, path: string, body?: unknown) =>
      Effect.promise(async () => {
        const res = await handler(
          new Request(`http://supercode.local${path}`, {
            method,
            headers: { "content-type": "application/json" },
            ...(body === undefined ? {} : { body: JSON.stringify(body) }),
          }),
        )
        return { status: res.status, body: (await res.json()) as T }
      })
    const created = yield* call<{ data: { id: string } }>("POST", "/api/session", { location: { directory: tmp.path } })
    const id = created.body.data.id

    const first = yield* call<{ data: Descriptor }>("GET", `/api/presentation/${id}`)
    expect(first.status).toBe(200)
    expect(first.body.data).toMatchObject({ id: `${id}:execution`, version: 1, card: { status: "completed" } })
    expect(first.body.data.actions).toEqual([])
    expect((yield* call<{ data: Descriptor }>("GET", `/api/presentation/${id}`)).body).toEqual(first.body)

    const missing = yield* call("GET", "/api/presentation/ses_missing")
    expect(missing.status).toBe(404)

    const desc = first.body.data
    const req = {
      descriptorID: desc.id,
      version: desc.version,
      revision: desc.revision,
      actionID: "open_diff",
      clientKey: crypto.randomUUID(),
    }
    const act = (body: unknown) => call<{ data: Outcome }>("POST", `/api/presentation/${id}/action`, body)
    const rejected = yield* act(req)
    expect(rejected).toMatchObject({
      status: 200,
      body: { data: { status: "rejected", reason: "unknown_action", duplicate: false } },
    })
    expect((yield* act(req)).body.data).toEqual({ ...rejected.body.data, duplicate: true })

    expect((yield* act({ ...req, clientKey: "not-a-uuid" })).status).toBe(400)
    expect((yield* act({ ...req, revision: -1 })).status).toBe(400)
    expect((yield* act({ descriptorID: desc.id })).status).toBe(400)
    expect((yield* call("POST", "/api/presentation/ses_missing/action", req)).status).toBe(404)
  }),
)
