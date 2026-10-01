import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

type Message = { from: string; to: string; text: string }

it.live("lists messages in a session tree with display names", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-mailbox-tree-")))
    const handler = yield* ServerFetch.make({
      app: { version: "test-version" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const call = <T,>(method: string, path: string, body?: unknown) =>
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
    const session = (title?: string) =>
      call<{ data: { id: string } }>("POST", "/api/session", {
        location: { directory: tmp.path },
        ...(title ? { title } : {}),
      }).pipe(Effect.map((res) => res.body.data.id))
    const root = yield* session("planner")
    const other = yield* session()

    yield* call("POST", `/api/session/${root}/mailbox`, { text: "first", kind: "result" })
    yield* call("POST", `/api/session/${root}/mailbox`, { text: "second", kind: "result" })
    yield* call("POST", `/api/session/${other}/mailbox`, { text: "elsewhere", kind: "result" })

    const tree = yield* call<{ data: Message[]; names: Record<string, string> }>(
      "GET",
      `/api/session/${root}/mailbox/tree`,
    )
    expect(tree.status).toBe(200)
    expect(tree.body.data.map((item) => item.text)).toEqual(["first", "second"])
    expect(tree.body.data[0]).toMatchObject({ from: "user", to: root })
    expect(tree.body.names).toEqual({ [root]: "planner" })

    const elsewhere = yield* call<{ data: Message[]; names: Record<string, string> }>(
      "GET",
      `/api/session/${other}/mailbox/tree`,
    )
    expect(elsewhere.body.data.map((item) => item.text)).toEqual(["elsewhere"])
    expect(elsewhere.body.names[other]).toBe(other.slice(-6))

    expect((yield* call("GET", "/api/session/ses_missing/mailbox/tree")).status).toBe(404)
  }),
)
