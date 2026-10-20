// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { SupercodeTerminalsApi } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import type { PtySocket } from "../model/ptyStream"
import { loadPanes, type PaneStore } from "../model/paneOwnership"
import { DetachedTerminal, detachedParams } from "./DetachedTerminal"
import { ServerTerminals, type TerminalTransport } from "./ServerTerminals"

const xterm = vi.hoisted(() => ({ disposed: 0, opened: 0 }))
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80
    rows = 24
    open() {
      xterm.opened++
    }
    resize() {}
    write() {}
    writeln() {}
    onData() {
      return { dispose() {} }
    }
    dispose() {
      xterm.disposed++
    }
  },
}))

const roots: ReturnType<typeof createRoot>[] = []
const hosts: HTMLDivElement[] = []
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  xterm.disposed = 0
  xterm.opened = 0
})
afterEach(() => {
  roots.splice(0).forEach((r) => act(() => r.unmount()))
  hosts.splice(0).forEach((h) => h.remove())
  vi.unstubAllGlobals()
})

async function mount(el: ReturnType<typeof createElement>) {
  const host = document.createElement("div")
  document.body.append(host)
  const root = createRoot(host)
  hosts.push(host)
  roots.push(root)
  await act(async () => root.render(el))
  return host
}

const button = (host: HTMLElement, text: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent === text)

function sharedStore(): PaneStore {
  let raw: string | null = null
  return { read: () => raw, write: (v) => void (raw = v) }
}

function server() {
  const attaches: { ptyID: string; takeover: boolean; closed: boolean }[] = []
  const killed: string[] = []
  const api: SupercodeTerminalsApi = {
    list: async (sessionID) => [{ id: "pty_a", sessionID, title: "build", cwd: "/repo", running: true }],
    snapshot: async () => ({ size: { cols: 80, rows: 24 }, tail: 3, checkpoint: "" }),
    attach: async (input) => {
      const rec = { ptyID: input.ptyID, takeover: input.takeover, closed: false }
      attaches.push(rec)
      const socket: PtySocket = {
        readyState: 1,
        send() {},
        close: () => void (rec.closed = true),
        addEventListener() {},
      }
      return socket
    },
  }
  const t: TerminalTransport = {
    terminals: api,
    conversations: { rootSessions: async () => [{ id: "ses_1", title: "main" }] } as TerminalTransport["conversations"],
  }
  return { t, attaches, killed }
}

describe("detachable server terminals", () => {
  it("pops a terminal out without ending it, re-docks it, and never lets two windows own it", async () => {
    const store = sharedStore()
    const { t, attaches } = server()
    const opened: string[] = []
    const now = 1000
    const home = await mount(
      createElement(ServerTerminals, {
        directory: "/repo",
        transport: t,
        store,
        owner: "home",
        now: () => now,
        openWindow: (url) => (opened.push(url), true),
      }),
    )
    const other = await mount(
      createElement(ServerTerminals, { directory: "/repo", transport: t, store, owner: "other", now: () => now }),
    )

    await act(async () => button(home, "Open")!.click())
    expect(attaches).toEqual([{ ptyID: "pty_a", takeover: true, closed: false }])
    expect(home.textContent).toContain("open here")

    await act(async () => window.dispatchEvent(new Event("storage")))
    expect(button(other, "Open")).toBeUndefined()
    expect(button(other, "Re-dock")).toBeDefined()

    await act(async () => button(home, "Pop out")!.click())
    expect(attaches[0]!.closed).toBe(true)
    const params = detachedParams(new URL(opened[0]!).search)!
    expect(params).toMatchObject({ ptyID: "pty_a", sessionID: "ses_1", home: "home" })
    expect(loadPanes(store)["pty_a"]).toMatchObject({ state: "detached", owner: params.owner })

    let closedPopup = 0
    const popup = await mount(
      createElement(DetachedTerminal, { params, transport: t, store, close: () => closedPopup++, now: () => now }),
    )
    expect(popup.querySelector('[aria-label="Detached terminal"]')).not.toBeNull()
    expect(attaches).toHaveLength(2)
    expect(attaches[1]).toEqual({ ptyID: "pty_a", takeover: true, closed: false })

    await act(async () => window.dispatchEvent(new Event("storage")))
    expect(home.textContent).toContain("detached in another window")
    expect(button(home, "Open")).toBeUndefined()

    await act(async () => button(home, "Re-dock")!.click())
    expect(loadPanes(store)["pty_a"]).toMatchObject({ state: "docked", owner: "home" })
    await act(async () => window.dispatchEvent(new Event("storage")))
    expect(closedPopup).toBeGreaterThan(0)
    expect(attaches[1]!.closed).toBe(true)
    expect(attaches.at(-1)).toEqual({ ptyID: "pty_a", takeover: true, closed: false })
    expect(home.textContent).toContain("open here")
  })

  it("frees the terminal when the pop-out window goes away and when its heartbeat stops", async () => {
    const store = sharedStore()
    const { t, attaches } = server()
    const now = 1000
    const opened: string[] = []
    const home = await mount(
      createElement(ServerTerminals, {
        directory: "/repo",
        transport: t,
        store,
        owner: "home",
        now: () => now,
        openWindow: (url) => (opened.push(url), true),
      }),
    )
    await act(async () => button(home, "Open")!.click())
    await act(async () => button(home, "Pop out")!.click())
    const params = detachedParams(new URL(opened[0]!).search)!
    await mount(createElement(DetachedTerminal, { params, transport: t, store, close: () => {}, now: () => now }))
    expect(attaches.length).toBeGreaterThan(0)

    await act(async () => window.dispatchEvent(new Event("pagehide")))
    expect(loadPanes(store)["pty_a"]).toMatchObject({ owner: null })
    await act(async () => window.dispatchEvent(new Event("storage")))
    expect(button(home, "Open")).toBeDefined()
    await act(async () => button(home, "Open")!.click())
    expect(loadPanes(store)["pty_a"]).toMatchObject({ owner: "home", state: "docked" })
  })

  it("reports a blocked pop-out and keeps the terminal docked", async () => {
    const store = sharedStore()
    const { t } = server()
    const home = await mount(
      createElement(ServerTerminals, {
        directory: "/repo",
        transport: t,
        store,
        owner: "home",
        openWindow: () => false,
      }),
    )
    await act(async () => button(home, "Open")!.click())
    await act(async () => button(home, "Pop out")!.click())
    expect(home.querySelector('[role="alert"]')?.textContent).toContain("blocked")
    expect(loadPanes(store)["pty_a"]).toMatchObject({ owner: "home", state: "docked" })
  })

  it("shows a takeover prompt in a pop-out that no longer owns the terminal", async () => {
    const store = sharedStore()
    const { t } = server()
    const popup = await mount(
      createElement(DetachedTerminal, {
        params: { ptyID: "pty_a", sessionID: "ses_1", owner: "pop", home: "home" },
        transport: t,
        store,
        close: () => {},
      }),
    )
    expect(popup.querySelector('[role="alert"]')?.textContent).toContain("another window")
    await act(async () => button(popup, "Take over here")!.click())
    expect(loadPanes(store)["pty_a"]).toMatchObject({ owner: "pop", state: "detached" })
  })
})
