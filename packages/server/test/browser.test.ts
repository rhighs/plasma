import { expect } from "bun:test"
import fs from "node:fs/promises"
import path from "node:path"
import { Effect, Schedule } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

const TOKEN = "t".repeat(40)
const CAPS = ["page.text", "page.navigate", "page.pointer.selector", "page.screenshot"]

type Tab = { id: number; title: string; url: string; active: boolean }
type Json = Record<string, unknown>

const makeBridge = (file: string) => {
  const state = {
    tabs: [{ id: 1, title: "user tab", url: "https://user.example/", active: true }] as Tab[],
    calls: [] as Json[],
    next: 10,
    connected: true,
    caps: CAPS,
    server: undefined as ReturnType<typeof Bun.serve> | undefined,
  }
  const listen = async () => {
    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      async fetch(req): Promise<Response> {
        if (req.headers.get("authorization") !== `Bearer ${TOKEN}`) return Response.json({ ok: false }, { status: 401 })
        const body = (await req.json()) as Json
        state.calls.push(body)
        if (body.op === "status") {
          return Response.json({
            ok: true,
            result: {
              port: state.server?.port ?? 0,
              connected: state.connected,
              paired: true,
              extension: { version: "0.3.0", capabilities: state.caps },
              events: [],
            },
          })
        }
        if (!state.connected) return Response.json({ ok: false, error: "browser bridge: extension not connected" })
        const params = (body.params ?? {}) as Json
        if (body.method === "tabs.list") return Response.json({ ok: true, result: state.tabs })
        if (body.method === "tabs.open") {
          const tab = { id: state.next++, title: "new", url: String(params.url), active: true }
          state.tabs.push(tab)
          return Response.json({ ok: true, result: { id: tab.id, url: tab.url } })
        }
        if (body.method === "page.navigate") {
          const tab = state.tabs.find((item) => item.id === params.tabId)
          if (!tab) return Response.json({ ok: false, error: `tab ${params.tabId} not found` })
          tab.url = String(params.url)
          return Response.json({ ok: true, result: { tabId: tab.id, url: tab.url, loaded: true } })
        }
        if (body.method === "page.screenshot") {
          return Response.json({
            ok: true,
            result: { tabId: params.tabId, data: Buffer.from("png").toString("base64") },
          })
        }
        return Response.json({ ok: false, error: "unknown method" }, { status: 400 })
      },
    })
    state.server = server
    await fs.writeFile(
      file,
      JSON.stringify({ port: server.port, controlToken: TOKEN, pid: process.pid, updatedAt: new Date().toISOString() }),
    )
  }
  return { state, listen, stop: () => state.server?.stop(true) }
}

const harness = (rules: Array<{ action: string; resource: string; effect: string }>) =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-browser-api-")))
    const file = path.join(tmp.path, "bridge.json")
    const previous = process.env.SUPERCODE_BROWSER_STATE_FILE
    process.env.SUPERCODE_BROWSER_STATE_FILE = file
    const bridge = makeBridge(file)
    yield* Effect.addFinalizer(() =>
      Effect.sync(() => {
        bridge.stop()
        if (previous === undefined) delete process.env.SUPERCODE_BROWSER_STATE_FILE
        else process.env.SUPERCODE_BROWSER_STATE_FILE = previous
      }),
    )
    const handler = yield* ServerFetch.make({
      app: { version: "test" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
      config: {
        directory: tmp.path,
        project: false,
        content: JSON.stringify({
          permissions: rules,
        }),
      },
    })
    const call = (method: string, url: string, body?: unknown) =>
      Effect.promise(async () => {
        const res = await handler(
          new Request(`http://supercode.local${url}`, {
            method,
            headers: { "content-type": "application/json" },
            ...(body === undefined ? {} : { body: JSON.stringify(body) }),
          }),
        )
        return { status: res.status, body: (await res.json()) as Json }
      })
    const session = () =>
      call("POST", "/api/session", { location: { directory: tmp.path } }).pipe(
        Effect.map((res) => (res.body.data as { id: string }).id),
      )
    yield* call("GET", `/api/agent?location[directory]=${encodeURIComponent(tmp.path)}`).pipe(
      Effect.filterOrFail((res) =>
        (res.body.data as Array<{ permissions: Array<{ action: string }> }>).some((agent) =>
          agent.permissions.some((rule) => rule.action === "browser"),
        ),
      ),
      Effect.retry(Schedule.spaced("10 millis")),
      Effect.timeout("2 seconds"),
    )
    const base = (id: string) => `/api/session/${id}/browser`
    return { tmp, bridge, call, session, base }
  })

it.live("drives a session-owned browser pane through the bridge control socket", () =>
  Effect.gen(function* () {
    const { bridge, call, session, base } = yield* harness([
      { action: "browser", resource: "*", effect: "allow" },
      { action: "browser", resource: "https://blocked.example/*", effect: "deny" },
    ])
    const a = yield* session()
    const b = yield* session()

    expect((yield* call("GET", "/api/browser")).body).toMatchObject({ available: false, connected: false })
    expect((yield* call("GET", `${base(a)}/page`)).status).toBe(503)

    yield* Effect.promise(bridge.listen)
    expect((yield* call("GET", "/api/browser")).body).toMatchObject({
      available: true,
      connected: true,
      paired: true,
      stale: false,
      extension: { version: "0.3.0" },
    })

    const opened = yield* call("POST", `${base(a)}/navigate`, { url: "https://docs.example/" })
    expect(opened).toMatchObject({ status: 200, body: { url: "https://docs.example/", loaded: true } })
    const tabId = opened.body.tabId as number

    const listed = yield* call("GET", `${base(b)}/page`)
    expect(listed.body.data).toEqual([
      { id: 1, title: "user tab", url: "https://user.example/", active: true },
      { id: tabId, title: "new", url: "https://docs.example/", active: true, owner: a },
    ])

    const foreign = yield* call("POST", `${base(b)}/navigate`, { url: "https://x.example/", tabId })
    expect(foreign.status).toBe(409)
    expect((yield* call("POST", `${base(b)}/screenshot`, { tabId })).status).toBe(409)

    const moved = yield* call("POST", `${base(a)}/navigate`, { url: "https://docs.example/next", tabId })
    expect(moved).toMatchObject({ status: 200, body: { tabId, url: "https://docs.example/next" } })

    const shot = yield* call("POST", `${base(a)}/screenshot`, {})
    expect(shot).toMatchObject({
      status: 200,
      body: { tabId, mime: "image/png", data: Buffer.from("png").toString("base64") },
    })
    expect((yield* call("POST", `${base(b)}/screenshot`, {})).status).toBe(400)

    const before = bridge.state.calls.length
    const denied = yield* call("POST", `${base(a)}/navigate`, { url: "https://blocked.example/x" })
    expect(denied.status).toBe(403)
    expect(bridge.state.calls).toHaveLength(before)

    expect((yield* call("GET", `${base("sc_missing")}/page`)).status).toBe(404)

    bridge.state.tabs = bridge.state.tabs.filter((tab) => tab.id !== tabId)
    const gone = yield* call("POST", `${base(a)}/screenshot`, { tabId })
    expect(gone).toMatchObject({ status: 400, body: { kind: "browser_tab_not_found" } })
    const afterClose = yield* call("POST", `${base(a)}/screenshot`, {})
    expect(afterClose).toMatchObject({ status: 400, body: { kind: "browser_no_tab" } })

    bridge.state.connected = false
    expect((yield* call("GET", "/api/browser")).body).toMatchObject({ available: true, connected: false })
    expect((yield* call("GET", `${base(a)}/page`)).status).toBe(503)

    bridge.stop()
    expect((yield* call("GET", "/api/browser")).body).toMatchObject({ available: false })
    bridge.state.connected = true
    yield* Effect.promise(bridge.listen)
    const again = yield* call("POST", `${base(a)}/navigate`, { url: "https://docs.example/again" })
    expect(again.status).toBe(200)

    bridge.state.caps = ["page.text"]
    expect((yield* call("GET", "/api/browser")).body).toMatchObject({ connected: true, stale: true })
  }).pipe(Effect.scoped),
)
