import { expect } from "bun:test"
import { Effect } from "effect"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

const render = (body: unknown) =>
  Effect.gen(function* () {
    const handler = yield* ServerFetch.make({
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    return yield* Effect.promise(() =>
      handler(
        new Request("http://plasma.local/api/mermaid", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        }),
      ).then(async (res) => {
        expect(res.status).toBe(200)
        return (await res.json()) as { data: { kind: string; lines: { text: string; style?: string }[][] } | null }
      }),
    )
  })

it.live("lays out a flowchart as styled lines", () =>
  Effect.gen(function* () {
    const res = yield* render({ source: "graph LR\n  A[Start] --> B[End]", width: 80 })
    expect(res.data?.kind).toBe("flowchart")
    const text = res.data?.lines.map((line) => line.map((run) => run.text).join("")).join("\n") ?? ""
    expect(text).toContain("Start")
    expect(text).toContain("End")
    expect(res.data?.lines.flat().some((run) => run.style === "edge")).toBe(true)
  }),
)

it.live("answers null for text that is no diagram", () =>
  Effect.gen(function* () {
    const res = yield* render({ source: "hello world", width: 80 })
    expect(res.data).toBeNull()
  }),
)
