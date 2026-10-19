import { expect } from "bun:test"
import { Effect } from "effect"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

type Wire = {
  _tag?: string
  data: {
    sessionID?: string
    deduped: boolean
    session: { id: string; metadata: { nativeImport: { capabilities: { nativeResume: boolean } } } }
  }
}

const setup = Effect.gen(function* () {
  const handler = yield* ServerFetch.make({
    app: { version: "test" },
    database: { path: ":memory:" },
    fs: { filewatcher: false },
  })
  return (path: string, body: unknown, status = 200) =>
    Effect.promise(async () => {
      const response = await handler(
        new Request(`http://supercode.local${path}`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        }),
      )
      const json = (await response.json()) as Wire
      expect(response.status).toBe(status)
      return json
    })
})

const content = [
  { type: "user", sessionId: "c-1", cwd: "/w", timestamp: "2026-01-01T00:00:00Z", message: { content: "Hello there" } },
  {
    type: "assistant",
    sessionId: "c-1",
    timestamp: "2026-01-01T00:00:01Z",
    message: { content: [{ type: "text", text: "Hi" }] },
  },
]
  .map((line) => JSON.stringify(line))
  .join("\n")

it.live("previews, imports and dedupes native history over HTTP", () =>
  Effect.gen(function* () {
    const request = yield* setup
    const preview = yield* request("/api/experimental/session/import/native/preview", { source: "claude", content })
    expect(preview.data).toMatchObject({
      sourceID: "c-1",
      messages: 2,
      capabilities: { nativeResume: false, contextHandoff: true },
    })
    expect(preview.data.sessionID).toBeUndefined()
    const first = yield* request("/api/experimental/session/import/native", { source: "claude", content })
    const again = yield* request("/api/experimental/session/import/native", { source: "claude", content })
    expect(first.data.deduped).toBe(false)
    expect(again.data.deduped).toBe(true)
    expect(again.data.session.id).toBe(first.data.session.id)
    expect(first.data.session.metadata.nativeImport.capabilities.nativeResume).toBe(false)
    const after = yield* request("/api/experimental/session/import/native/preview", { source: "claude", content })
    expect(after.data.sessionID).toBe(first.data.session.id)
  }).pipe(Effect.scoped),
)

it.live("rejects content without a conversation for the chosen source", () =>
  Effect.gen(function* () {
    const request = yield* setup
    const error = yield* request("/api/experimental/session/import/native", { source: "codex", content }, 400)
    expect(error._tag).toBe("InvalidRequestError")
  }).pipe(Effect.scoped),
)
