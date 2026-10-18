import { expect } from "bun:test"
import { Database } from "bun:sqlite"
import { Effect } from "effect"
import path from "path"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

it.live("rejects conflicting fork boundaries and null-only-where-supported wire fields", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-fork-api-")))
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const request = (path: string, body: unknown) =>
      Effect.promise(async () => {
        const response = await handler(
          new Request(`http://supercode.local${path}`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(body),
          }),
        )
        return { status: response.status, body: (await response.json()) as Record<string, unknown> }
      })
    const created = yield* request("/api/session", { location: { directory: tmp.path } })
    expect(created.status).toBe(200)
    const sessionID = (created.body.data as { id: string }).id
    const fork = (payload: unknown) => request(`/api/session/${sessionID}/fork`, payload)
    const messageID = "msg_test"

    expect(yield* fork({ before: messageID, through: null })).toMatchObject({
      status: 400,
      body: { _tag: "InvalidRequestError", field: "through" },
    })
    expect(yield* fork({ before: messageID, through: messageID })).toMatchObject({
      status: 400,
      body: { _tag: "InvalidRequestError", field: "through" },
    })
    for (const field of ["before", "appended"] as const) {
      const rejected = yield* fork({ [field]: null })
      expect(rejected.status).toBe(400)
    }
    const accepted = yield* fork({
      through: null,
      appended: {
        question: "Why?",
        answer: "Because.",
        agent: "build",
        model: { id: "model", providerID: "provider" },
      },
    })
    expect(accepted).toMatchObject({ status: 200, body: { data: { fork: { boundary: { type: "empty" } } } } })
  }),
)

it.live("serializes stored v2 forks from session.log with version 2", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-fork-log-")))
    const databasePath = path.join(tmp.path, "session-log.sqlite")
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: databasePath },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const post = (url: string, body: unknown) =>
      Effect.promise(async () => {
        const response = await handler(
          new Request(`http://supercode.local${url}`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(body),
          }),
        )
        expect(response.status).toBe(200)
        return (await response.json()) as { data: { id: string } }
      })
    const parent = yield* post("/api/session", { location: { directory: tmp.path } })
    const fork = yield* post(`/api/session/${parent.data.id}/fork`, {
      through: null,
      appended: {
        question: "Question",
        answer: "Answer",
        agent: "build",
        model: { id: "model", providerID: "provider" },
      },
    })
    // The embedded server doesn't persist events by default. Seed a historical
    // fork row alongside its existing projection to exercise log serialization.
    const db = yield* Effect.acquireRelease(
      Effect.sync(() => new Database(databasePath)),
      (db) => Effect.sync(() => db.close()),
    )
    db.query("INSERT INTO event (id, aggregate_id, seq, created, type, data) VALUES (?, ?, ?, ?, ?, ?)").run(
      "evt_legacy_fork",
      fork.data.id,
      0,
      Date.now(),
      "session.forked.2",
      JSON.stringify({
        sessionID: fork.data.id,
        parentID: parent.data.id,
        boundary: { type: "through", messageID: "msg_legacy" },
      }),
    )
    const response = yield* Effect.promise(() =>
      handler(new Request(`http://supercode.local/api/experimental/session/${fork.data.id}/log`)),
    )
    expect(response.status).toBe(200)
    const text = yield* Effect.promise(() => response.text())
    const frame = text
      .split("\n")
      .filter((line) => line.startsWith("data: "))
      .find((line) => line.includes('"session.forked"'))
    expect(frame).toBeDefined()
    const event = JSON.parse(frame!.slice("data: ".length)) as { durable?: { version: number }; data?: unknown }
    expect(event).toMatchObject({
      type: "session.forked",
      durable: { version: 2 },
      data: { boundary: { type: "through", messageID: "msg_legacy" } },
    })
  }),
)
