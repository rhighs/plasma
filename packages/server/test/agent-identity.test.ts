import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"

const exists = (file: string) =>
  Effect.promise(() =>
    fs.stat(file).then(
      () => true,
      () => false,
    ),
  )

const setup = Effect.gen(function* () {
  const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-agent-identity-")))
  const global = path.join(tmp.path, "global")
  const project = path.join(tmp.path, "project")
  yield* Effect.promise(() =>
    Promise.all([fs.mkdir(global, { recursive: true }), fs.mkdir(project, { recursive: true })]),
  )
  yield* Effect.promise(() =>
    fs.writeFile(
      path.join(project, "supercode.json"),
      JSON.stringify({
        agents: {
          reviewer: {
            model: "openai/gpt-test#high",
            system: "Review the diff carefully.",
            description: "Reviews diffs",
            mode: "primary",
            color: "#336699",
            steps: 7,
            timeout: 1000,
            request: { headers: { authorization: "Bearer SECRET-TOKEN" }, body: { api_key: "SECRET-KEY" } },
            permissions: [{ action: "edit", resource: "*", effect: "deny" }],
          },
        },
      }),
    ),
  )
  const server = yield* startServer(global)
  const call = (method: string, route: string, body?: unknown) =>
    Effect.promise(async () => {
      const url = new URL(route, server.base)
      url.searchParams.set("location[directory]", project)
      const res = await fetch(url, {
        method,
        headers: { ...server.headers, "content-type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
      })
      return { status: res.status, body: (await res.json().catch(() => undefined)) as any }
    })
  const session = (agent?: string) =>
    call("POST", "/api/session", { title: "Good work", agent, location: { directory: project } }).pipe(
      Effect.map((res) => res.body.data),
    )
  return { global, project, call, session }
})

it.live("saves a session agent to project scope with provenance and no secrets", () =>
  Effect.gen(function* () {
    const ctx = yield* setup
    const session = yield* ctx.session("reviewer")

    const saved = yield* ctx.call("POST", "/api/agent", {
      sessionID: session.id,
      id: "my-reviewer",
      scope: "project",
      description: "Saved reviewer",
    })
    expect(saved.status).toBe(200)
    expect(saved.body.data).toMatchObject({
      id: "my-reviewer",
      description: "Saved reviewer",
      system: "Review the diff carefully.",
      steps: 7,
      timeout: 1000,
      color: "#336699",
      model: { providerID: "openai", id: "gpt-test", variant: "high" },
      provenance: { sessionID: session.id, title: "Good work", agent: "reviewer" },
    })
    expect(saved.body.data.permissions).toEqual(
      expect.arrayContaining([{ action: "edit", resource: "*", effect: "deny" }]),
    )

    const text = yield* Effect.promise(() =>
      fs.readFile(path.join(ctx.project, ".supercode", "agents", "my-reviewer.md"), "utf8"),
    )
    expect(text).toContain("Review the diff carefully.")
    expect(text).not.toContain("SECRET")
    expect(text).not.toContain("authorization")

    const listed = yield* ctx.call("GET", "/api/agent")
    expect(listed.body.data.map((agent: { id: string }) => agent.id)).toContain("my-reviewer")
  }),
)

it.live("saves to global scope outside the repository", () =>
  Effect.gen(function* () {
    const ctx = yield* setup
    const session = yield* ctx.session("reviewer")
    const saved = yield* ctx.call("POST", "/api/agent", { sessionID: session.id, id: "global-one", scope: "global" })
    expect(saved.status).toBe(200)
    expect(yield* exists(path.join(ctx.global, "agents", "global-one.md"))).toBe(true)
    expect(yield* exists(path.join(ctx.project, ".supercode", "agents", "global-one.md"))).toBe(false)
  }),
)

it.live("rejects duplicates, existing names, invalid names and unknown sessions", () =>
  Effect.gen(function* () {
    const ctx = yield* setup
    const session = yield* ctx.session("reviewer")
    const body = { sessionID: session.id, id: "dup", scope: "project" }
    expect((yield* ctx.call("POST", "/api/agent", body)).status).toBe(200)
    expect((yield* ctx.call("POST", "/api/agent", body)).status).toBe(409)
    expect((yield* ctx.call("POST", "/api/agent", { ...body, id: "reviewer" })).status).toBe(409)
    expect((yield* ctx.call("POST", "/api/agent", { ...body, id: "../escape" })).status).toBe(400)
    expect((yield* ctx.call("POST", "/api/agent", { ...body, sessionID: "ses_missing", id: "other" })).status).toBe(404)
    expect(yield* exists(path.join(ctx.project, "escape.md"))).toBe(false)
  }),
)

it.live("records the parent of a saved subagent", () =>
  Effect.gen(function* () {
    const ctx = yield* setup
    const parent = yield* ctx.session("reviewer")
    const child = yield* ctx.call("POST", "/api/experimental/session/import", {
      info: { ...parent, id: "ses_child_identity", parentID: parent.id, title: "Child", agent: "reviewer" },
      messages: [],
    })
    expect(child.status).toBe(200)
    const saved = yield* ctx.call("POST", "/api/agent", {
      sessionID: "ses_child_identity",
      id: "from-child",
      scope: "project",
    })
    expect(saved.status).toBe(200)
    expect(saved.body.data.provenance.parent).toEqual({ sessionID: parent.id, agent: "reviewer" })
  }),
)

it.live("a saved agent is discovered by a fresh server", () =>
  Effect.gen(function* () {
    const ctx = yield* setup
    const session = yield* ctx.session("reviewer")
    yield* ctx.call("POST", "/api/agent", { sessionID: session.id, id: "durable", scope: "project" })

    const restarted = yield* startServer(ctx.global)
    const url = new URL("/api/agent/durable", restarted.base)
    url.searchParams.set("location[directory]", ctx.project)
    const res = yield* Effect.promise(() => fetch(url, { headers: restarted.headers }))
    const body: any = yield* Effect.promise(() => res.json())
    expect(res.status).toBe(200)
    expect(body.data).toMatchObject({ id: "durable", steps: 7, provenance: { sessionID: session.id } })
  }),
)

it.live("updates a saved agent and rejects unsaved ones", () =>
  Effect.gen(function* () {
    const ctx = yield* setup
    const session = yield* ctx.session("reviewer")
    yield* ctx.call("POST", "/api/agent", { sessionID: session.id, id: "editable", scope: "project" })

    const updated = yield* ctx.call("PATCH", "/api/agent/editable", { description: "Edited", steps: 3 })
    expect(updated.status).toBe(200)
    expect(updated.body.data).toMatchObject({ description: "Edited", steps: 3, system: "Review the diff carefully." })
    const text = yield* Effect.promise(() =>
      fs.readFile(path.join(ctx.project, ".supercode", "agents", "editable.md"), "utf8"),
    )
    expect(text).toContain("Edited")

    expect((yield* ctx.call("PATCH", "/api/agent/reviewer", { description: "x" })).status).toBe(404)

    const dir = path.join(ctx.project, ".supercode", "agents")
    const hand = "---\ndescription: Hand written\nmode: subagent\n---\nBody\n"
    yield* Effect.promise(() => fs.writeFile(path.join(dir, "hand.md"), hand))
    expect((yield* ctx.call("PATCH", "/api/agent/hand", { description: "x" })).status).toBe(404)
    expect(yield* Effect.promise(() => fs.readFile(path.join(dir, "hand.md"), "utf8"))).toBe(hand)

    const outside = path.join(ctx.project, ".supercode", "outside.md")
    yield* Effect.promise(() => fs.writeFile(outside, hand))
    expect((yield* ctx.call("PATCH", "/api/agent/..%2Foutside", { description: "x" })).status).toBe(400)
    expect(yield* Effect.promise(() => fs.readFile(outside, "utf8"))).toBe(hand)
  }),
)
