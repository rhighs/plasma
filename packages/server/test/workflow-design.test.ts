import { expect } from "bun:test"
import { Generate } from "@supercode/core/generate"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { Effect, Layer } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

const state = { reply: "", prompts: [] as string[] }

const generate = makeLocationNode({
  service: Generate.Service,
  layer: Layer.succeed(
    Generate.Service,
    Generate.Service.of({
      text: (input) =>
        Effect.sync(() => {
          state.prompts.push(input.prompt)
          return state.reply
        }),
    }),
  ),
  deps: [],
})

const proposal = (tasks: unknown[]) =>
  JSON.stringify({
    name: "ship",
    roles: [
      { id: "dev", name: "Developer" },
      { id: "rev", name: "Reviewer" },
    ],
    tasks,
  })

const build = { id: "build", title: "Build", prompt: "Build it", role: "dev", dependsOn: [] }
const review = (id: string) => ({
  id,
  title: id,
  prompt: "Review",
  role: "rev",
  dependsOn: ["build"],
  gate: { kind: "review" },
})

it.live("revises, saves and lists workflow designs with validation and revision conflicts", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-workflow-design-")))
    const handler = yield* ServerFetch.make(
      {
        database: { path: ":memory:" },
        config: { directory: `${tmp.path}/global` },
        fs: { filewatcher: false },
        models: { fetch: false },
      },
      { overrides: [Generate.node.replace(generate)] },
    )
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
    const sessionID = (yield* call<{ data: { id: string } }>("POST", "/api/session", {
      location: { directory: tmp.path },
    })).body.data.id
    const base = `/api/session/${sessionID}/workflow/design`

    state.reply = proposal([build, review("review-a"), review("review-b")])
    const revised = yield* call<{ revision: number; tasks: { id: string }[] }>("POST", `${base}/revise`, {
      instruction: "two independent reviewers",
    })
    expect(revised.status).toBe(200)
    expect(revised.body.tasks.map((t) => t.id)).toEqual(["build", "review-a", "review-b"])
    expect(revised.body.revision).toBe(0)
    expect(state.prompts.at(-1)).toContain("two independent reviewers")
    expect((yield* call<{ data: unknown[] }>("GET", base)).body.data).toEqual([])

    state.reply = proposal([build, { ...review("review-a"), dependsOn: ["missing"] }])
    expect(yield* call("POST", `${base}/revise`, { instruction: "x" })).toMatchObject({
      status: 400,
      body: { _tag: "InvalidRequestError", message: expect.stringContaining('unknown task "missing"') },
    })
    state.reply = "I cannot do that"
    expect((yield* call("POST", `${base}/revise`, { instruction: "x" })).status).toBe(400)

    const saved = yield* call<{ revision: number }>("PUT", base, { design: revised.body })
    expect(saved).toMatchObject({ status: 200, body: { revision: 1, source: "project" } })
    expect(yield* call("PUT", base, { design: { ...revised.body, revision: 1 }, expectedRevision: 0 })).toMatchObject({
      status: 409,
    })
    const loop = { ...revised.body, tasks: [{ ...build, dependsOn: ["review-a"] }, ...revised.body.tasks.slice(1)] }
    expect(yield* call("PUT", base, { design: loop })).toMatchObject({
      status: 400,
      body: { message: expect.stringContaining("Dependencies form a loop") },
    })

    const listed = yield* call<{ data: { name: string; revision: number }[] }>("GET", base)
    expect(listed.body.data.map((d) => [d.name, d.revision])).toEqual([["ship", 1]])

    state.reply = proposal([build])
    const next = yield* call<{ revision: number }>("POST", `${base}/revise`, {
      instruction: "drop reviewers",
      name: "ship",
    })
    expect(next.body.revision).toBe(1)
    expect(state.prompts.at(-1)).toContain('"review-a"')

    expect((yield* call("GET", "/api/session/ses_missing/workflow/design")).status).toBe(404)
  }),
)
