import { createServer, type IncomingMessage, type Server } from "node:http"
import type { AddressInfo } from "node:net"
import { afterEach, describe, expect, it } from "vitest"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { capturePane, loadPane, navigatePane, ownership, readiness, readinessText } from "./browserPane"

type Row = Record<string, unknown>

type State = {
  status: Row
  pages: Row[]
  down: boolean
  denied: boolean
  requests: string[]
}

const READY = { available: true, connected: true, paired: true, stale: false }

const body = async (req: IncomingMessage): Promise<Row> => {
  const chunks: Buffer[] = []
  for await (const c of req) chunks.push(c as Buffer)
  const text = Buffer.concat(chunks).toString()
  return text ? (JSON.parse(text) as Row) : {}
}

const servers: Server[] = []

const fakeServer = async (state: State) => {
  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://x")
    const json = (status: number, val: unknown) => {
      res.writeHead(status, { "content-type": "application/json" })
      res.end(JSON.stringify(val))
    }
    state.requests.push(`${req.method} ${url.pathname}`)
    if (url.pathname === "/api/browser") return json(200, state.status)
    const route = url.pathname.match(/^\/api\/session\/ses_1\/browser\/(page|navigate|screenshot)$/)
    if (!route) return json(404, { _tag: "NotFound" })
    if (state.denied) return json(403, { _tag: "ForbiddenError", message: "Permission denied: browser" })
    if (state.down) return json(503, { _tag: "ServiceUnavailableError", message: "The browser bridge is unreachable" })
    if (route[1] === "page") return json(200, { data: state.pages })
    const input = await body(req)
    const tab = state.pages.find((page) => page.id === input.tabId)
    if (route[1] === "navigate") {
      if (typeof input.tabId === "number" && !tab)
        return json(400, { _tag: "InvalidRequestError", message: `Browser tab not found: ${input.tabId}` })
      if (tab?.owner && tab.owner !== "ses_1")
        return json(409, { _tag: "ConflictError", message: `Browser tab ${tab.id} belongs to session ${tab.owner}` })
      if (tab) tab.owner = "ses_1"
      if (!tab) state.pages.push({ id: 30, title: "new", url: input.url, active: true, owner: "ses_1" })
      return json(200, { tabId: tab?.id ?? 30, url: input.url, loaded: true })
    }
    if (typeof input.tabId === "number" && !tab)
      return json(400, { _tag: "InvalidRequestError", message: `Browser tab not found: ${input.tabId}` })
    return json(200, { tabId: input.tabId ?? 30, mime: "image/png", data: "cG5n" })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  servers.push(server)
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
  return createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "" }), headers: () => ({}) })
}

const state = (over: Partial<State> = {}): State => ({
  status: READY,
  pages: [
    { id: 1, title: "user", url: "https://user.example/", active: true },
    { id: 5, title: "other", url: "https://other.example/", active: false, owner: "ses_2" },
  ],
  down: false,
  denied: false,
  requests: [],
  ...over,
})

afterEach(async () => {
  await Promise.all(servers.splice(0).map((s) => new Promise((resolve) => s.close(resolve))))
})

describe("browser pane readiness", () => {
  it("separates a missing bridge, an unpaired and a disconnected extension, and a stale build", () => {
    expect(readiness({ available: false, connected: false, paired: false, stale: false })).toBe("no-bridge")
    expect(readiness({ available: true, connected: false, paired: false, stale: false })).toBe("unpaired")
    expect(readiness({ available: true, connected: false, paired: true, stale: false })).toBe("no-extension")
    expect(readiness({ available: true, connected: true, paired: true, stale: true })).toBe("stale")
    expect(readiness(READY)).toBe("ready")
    expect(readinessText("stale")).toContain("chrome://extensions")
  })

  it("attributes pages to this session, another session or nobody", () => {
    expect(ownership({ id: 1, active: false }, "ses_1")).toBe("free")
    expect(ownership({ id: 1, active: false, owner: "ses_1" }, "ses_1")).toBe("session")
    expect(ownership({ id: 1, active: false, owner: "ses_2" }, "ses_1")).toBe("other")
  })
})

describe("browser pane against the server routes", () => {
  it("lists pages only when the extension is usable and reports an unreachable server", async () => {
    const waiting = state({ status: { ...READY, connected: false } })
    const transport = await fakeServer(waiting)
    expect(await loadPane(transport, "ses_1", true)).toMatchObject({ reachable: true, pages: [] })
    expect(waiting.requests).toEqual(["GET /api/browser"])

    const ready = state()
    const snap = await loadPane(await fakeServer(ready), "ses_1", true)
    expect(snap.pages.map((page) => ownership(page, "ses_1"))).toEqual(["free", "other"])
    expect((await loadPane(await fakeServer(state()), "ses_1", false)).pages).toEqual([])

    const dead = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:1", password: "" }),
      headers: () => ({}),
    })
    expect(await loadPane(dead, "ses_1", true)).toEqual({ reachable: false, pages: [] })
  })

  it("surfaces a denied permission and recovers after the bridge reconnects", async () => {
    const st = state({ denied: true })
    const transport = await fakeServer(st)
    expect(await loadPane(transport, "ses_1", true)).toMatchObject({
      status: READY,
      pages: [],
      error: "Permission denied: browser",
    })

    st.denied = false
    st.down = true
    expect(await loadPane(transport, "ses_1", true)).toMatchObject({ error: "The browser bridge is unreachable" })

    st.down = false
    const back = await loadPane(transport, "ses_1", true)
    expect(back.error).toBeUndefined()
    expect(back.pages).toHaveLength(2)
  })

  it("opens a tab, takes it over for the session and captures it", async () => {
    const st = state()
    const transport = await fakeServer(st)
    const opened = await navigatePane(transport, "ses_1", " https://docs.example/ ")
    expect(opened).toEqual({ kind: "ok", tabId: 30, url: "https://docs.example/" })

    const pages = (await loadPane(transport, "ses_1", true)).pages
    expect(ownership(pages.find((page) => page.id === 30)!, "ses_1")).toBe("session")

    expect(await capturePane(transport, "ses_1")).toEqual({
      kind: "ok",
      tabId: 30,
      src: "data:image/png;base64,cG5n",
    })
  })

  it("rejects empty, foreign, stale-owned, denied and closed-tab actions without losing the cause", async () => {
    const st = state()
    const transport = await fakeServer(st)
    const pages = (await loadPane(transport, "ses_1", true)).pages
    const foreign = pages.find((page) => page.id === 5)!
    const before = st.requests.length

    expect(await navigatePane(transport, "ses_1", "  ")).toEqual({ kind: "rejected", message: "Enter a URL" })
    expect(await navigatePane(transport, "ses_1", "https://x.example/", foreign)).toEqual({
      kind: "rejected",
      message: "That tab belongs to another session",
    })
    expect(await capturePane(transport, "ses_1", foreign)).toEqual({
      kind: "rejected",
      message: "That tab belongs to another session",
    })
    expect(st.requests).toHaveLength(before)

    const free = pages.find((page) => page.id === 1)!
    st.pages[0] = { ...st.pages[0], owner: "ses_3" }
    expect(await navigatePane(transport, "ses_1", "https://x.example/", free)).toEqual({
      kind: "rejected",
      message: "Browser tab 1 belongs to session ses_3",
    })

    st.pages = st.pages.filter((page) => page.id !== 1)
    expect(await capturePane(transport, "ses_1", free)).toEqual({
      kind: "rejected",
      message: "Browser tab not found: 1",
    })

    st.denied = true
    expect(await navigatePane(transport, "ses_1", "https://x.example/")).toEqual({
      kind: "rejected",
      message: "Permission denied: browser",
    })
  })
})
