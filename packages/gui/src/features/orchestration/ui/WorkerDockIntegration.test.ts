// @vitest-environment happy-dom
import { act, createElement, Fragment } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it } from "vitest"
import { registerHarness } from "../../../integrations/harness/core/registry"
import { createSupercodeAdapter } from "../../../integrations/harness/providers/supercode/supercodeAdapter"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { resetWorkerDocks, workerDock } from "../model/workerDockStore"
import type { WorkerSource } from "../model/workerTree"
import { SupercodeWorkerDock } from "./SupercodeWorkerDock"
import { SupercodeWorkerTree, supercodeWorkerTree } from "./SupercodeWorkerTree"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const src = (id: string, parentID?: string, over: Partial<WorkerSource> = {}): WorkerSource => ({
  id,
  ...(parentID ? { parentID } : {}),
  title: id,
  updated: 1,
  ...over,
})

type Snap = { sources: WorkerSource[]; running: string[]; approvals: string[] }

let host: HTMLDivElement
let root: Root
let snap: Snap | Error
let gone: Set<string>
let interrupts: string[]
let viewed: { id: string; idle: number }[]
let focusedRoot: number

const msgs = (id: string) => [
  { id: `${id}-u`, type: "user", text: `task for ${id}`, time: { created: 1 } },
  {
    id: `${id}-a`,
    type: "assistant",
    time: { created: 2 },
    content: [
      { type: "text", text: `answer from ${id}` },
      {
        type: "tool",
        id: `${id}-t`,
        name: "bash",
        state: { status: "completed", input: {}, content: [{ type: "text", text: `out ${id}` }] },
      },
    ],
  },
]

const transport = () =>
  ({
    workerSnapshot: async () => {
      if (snap instanceof Error) throw snap
      return snap
    },
    workerTranscript: async (id: string) => (gone.has(id) ? null : { session: { id }, messages: msgs(id) }),
    markViewed: async (id: string, idle: number) => {
      viewed.push({ id, idle })
      if (!(snap instanceof Error))
        snap = { ...snap, sources: snap.sources.map((item) => (item.id === id ? { ...item, viewed: idle } : item)) }
    },
    interrupt: async (id: string) => void interrupts.push(id),
  }) as unknown as SupercodeTransport

beforeEach(() => {
  localStorage.clear()
  resetWorkerDocks()
  snap = {
    sources: [src("root"), src("child", "root"), src("grand", "child"), src("sib", "root")],
    running: [],
    approvals: [],
  }
  gone = new Set()
  interrupts = []
  viewed = []
  focusedRoot = 0
  registerHarness(createSupercodeAdapter(transport()))
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const flush = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))))
const refresh = () => act(async () => void (await supercodeWorkerTree("root").refresh()))

const mount = async (width = 2000) => {
  act(() =>
    root.render(
      createElement(
        Fragment,
        null,
        createElement(SupercodeWorkerTree, { rootID: "root", onSelectRoot: () => void focusedRoot++ }),
        createElement(SupercodeWorkerDock, { rootID: "root", onFocusRoot: () => void focusedRoot++, width }),
      ),
    ),
  )
  await flush()
  await flush()
}

const treeItem = (id: string) => host.querySelector<HTMLElement>(`[role='treeitem'][data-worker='${id}']`)!
const pane = (id: string) => host.querySelector<HTMLElement>(`[data-pane='${id}']`)
const panes = () => [...host.querySelectorAll("[data-pane]")].map((el) => el.getAttribute("data-pane"))
const click = (el: Element) => act(async () => (el as HTMLElement).click())
const pick = async (id: string) => {
  await click(treeItem(id))
  await flush()
}

describe("worker tree docking", () => {
  it("opens root -> child -> grandchild to the right with real transcripts and synchronized ancestry", async () => {
    await mount()
    expect(panes()).toEqual([])
    await pick("child")
    expect(focusedRoot).toBe(1)
    expect(panes()).toEqual(["child"])
    expect(pane("child")!.textContent).toContain("task for child")
    expect(pane("child")!.textContent).toContain("answer from child")
    expect(pane("child")!.textContent).toContain("bash (completed)")
    expect(pane("child")!.textContent).toContain("out child")
    await pick("grand")
    expect(panes()).toEqual(["child", "grand"])
    expect(pane("grand")!.textContent).toContain("answer from grand")
    expect(treeItem("grand").getAttribute("aria-selected")).toBe("true")
    expect(treeItem("child").getAttribute("data-lineage")).toBe("true")
    expect(treeItem("sib").getAttribute("data-lineage")).toBe("false")
    expect(host.querySelector("[aria-current='page']")!.textContent).toBe("grand")
    expect(workerDock("root").get().panes).toEqual(["child", "grand"])
  })

  it("reuses an open pane instead of duplicating the session", async () => {
    await mount()
    await pick("child")
    await pick("grand")
    await pick("child")
    expect(panes()).toEqual(["child", "grand"])
    expect(treeItem("child").getAttribute("aria-selected")).toBe("true")
  })

  it("replaces an unpinned sibling pane and keeps a pinned one", async () => {
    await mount()
    await pick("child")
    await pick("sib")
    expect(panes()).toEqual(["sib"])
    await pick("child")
    await click(pane("child")!.querySelector("[aria-label='Pin chat']")!)
    await pick("sib")
    expect(panes().toSorted()).toEqual(["child", "sib"])
    expect(pane("child")!.getAttribute("data-pinned")).toBe("true")
    await click(pane("child")!.querySelector("[aria-label='Unpin chat']")!)
    expect(pane("child")!.getAttribute("data-pinned")).toBe("false")
  })

  it("closing a pane is presentation only and never interrupts the agent", async () => {
    snap = { ...(snap as Snap), running: ["child"] }
    await mount()
    await pick("child")
    await click(pane("child")!.querySelector("[aria-label='Close chat']")!)
    expect(panes()).toEqual([])
    expect(interrupts).toEqual([])
    expect(treeItem("child").getAttribute("data-status")).toBe("running")
  })

  it("caps visible panes at three and lists the rest in an overflow menu without dropping execution depth", async () => {
    snap = {
      sources: [
        src("root"),
        ...["c1", "c2", "c3", "c4", "c5", "c6"].map((id, idx) => src(id, idx ? `c${idx}` : "root")),
      ],
      running: [],
      approvals: [],
    }
    await mount()
    for (const id of ["c1", "c2", "c3", "c4", "c5", "c6"]) await pick(id)
    expect(workerDock("root").get().panes).toHaveLength(6)
    expect(panes()).toEqual(["c4", "c5", "c6"])
    const overflow = host.querySelector<HTMLElement>("[data-dock-overflow]")!
    expect(overflow.textContent).toBe("3")
    await click(overflow)
    expect([...host.querySelectorAll("[data-overflow-item]")].map((el) => el.textContent)).toEqual(["c1", "c2", "c3"])
    await click(host.querySelector("[data-overflow-item='c2']")!)
    expect(panes()).toEqual(["c1", "c2", "c3"])
    expect(workerDock("root").get().selected).toBe("c2")
    expect(workerDock("root").get().panes).toHaveLength(6)
  })

  it("restores panes, pins, widths and selection after a remount", async () => {
    await mount()
    await pick("child")
    await pick("grand")
    await click(pane("child")!.querySelector("[aria-label='Pin chat']")!)
    await act(async () => {
      pane("grand")!
        .querySelector("[role='separator']")!
        .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }))
    })
    const before = workerDock("root").get()
    expect(before.widths.grand).toBe(436)
    expect(pane("grand")!.style.flex).toBe("0 0 436px")
    expect(pane("child")!.style.flex).toBe("0 0 420px")
    expect((host.querySelector("aside[aria-label='Agent chats']") as HTMLElement).style.flex).toBe("0 1 856px")
    act(() => root.unmount())
    root = createRoot(host)
    resetWorkerDocks()
    await mount()
    expect(workerDock("root").get()).toEqual(before)
    expect(panes()).toEqual(["child", "grand"])
    expect(pane("child")!.getAttribute("data-pinned")).toBe("true")
    expect(treeItem("grand").getAttribute("aria-selected")).toBe("true")
  })

  it("marks the opened session viewed through session.view and clears unread after refresh", async () => {
    snap = {
      ...(snap as Snap),
      sources: (snap as Snap).sources.map((item) => (item.id === "child" ? { ...item, idle: 7 } : item)),
    }
    await mount()
    expect(treeItem("child").getAttribute("data-unread")).toBe("true")
    await pick("grand")
    expect(viewed).toEqual([])
    await pick("child")
    await flush()
    expect(viewed).toEqual([{ id: "child", idle: 7 }])
    await pick("sib")
    await refresh()
    expect(treeItem("child").getAttribute("data-unread")).toBe("false")
    await refresh()
    expect(viewed).toHaveLength(1)
  })

  it("keeps panes through a reconnect and reports deleted or inaccessible sessions", async () => {
    await mount()
    await pick("grand")
    snap = new Error("offline")
    await refresh()
    expect(host.querySelector("[role='status']")!.textContent).toContain("Reconnecting")
    expect(panes()).toEqual(["child", "grand"])
    snap = {
      sources: [src("root"), src("child", "root"), src("sib", "root")],
      running: [],
      approvals: [],
    }
    await refresh()
    await flush()
    expect(host.querySelector("[role='status']")).toBeNull()
    expect(pane("grand")!.textContent).toContain("no longer available")
    expect(pane("child")!.textContent).toContain("answer from child")
    gone.add("child")
    await pick("sib")
    await pick("child")
    await flush()
    expect(pane("child")!.textContent).toContain("no longer available")
  })

  it("collapses to one focused chat with back navigation on a narrow screen", async () => {
    await mount(520)
    await pick("grand")
    const dock = host.querySelector<HTMLElement>("[aria-label='Agent chats']")!
    expect(dock.getAttribute("data-overlay")).toBe("true")
    expect(panes()).toEqual(["grand"])
    expect(workerDock("root").get().panes).toEqual(["child", "grand"])
    await click(host.querySelector("[data-dock-back]")!)
    expect(panes()).toEqual(["child"])
    await click(host.querySelector("[data-dock-back]")!)
    expect(host.querySelector("[aria-label='Agent chats']")).toBeNull()
    expect(focusedRoot).toBeGreaterThan(1)
    expect(workerDock("root").get().panes).toEqual(["child", "grand"])
  })

  it("renders a bounded window of a large tree and keeps keyboard navigation across it", async () => {
    snap = {
      sources: [src("root"), ...Array.from({ length: 600 }, (_, idx) => src(`w${idx}`, "root", { updated: idx + 2 }))],
      running: [],
      approvals: [],
    }
    await mount()
    const rows = () => host.querySelectorAll("[role='treeitem']").length
    expect(rows()).toBeLessThan(60)
    expect(treeItem("root").getAttribute("aria-setsize")).toBe("601")
    const box = host.querySelector<HTMLElement>("[data-virtual='true']")!
    await act(async () => {
      box.scrollTop = 26 * 300
      box.dispatchEvent(new Event("scroll", { bubbles: true }))
    })
    expect(host.querySelector("[data-worker='w300']")).not.toBeNull()
    expect(host.querySelector("[data-worker='w0']")).toBeNull()
    expect(rows()).toBeLessThan(60)
    await act(async () => {
      treeItem("w300").dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true, cancelable: true }))
    })
    await flush()
    expect(document.activeElement?.getAttribute("data-worker")).toBe("w599")
  })
})
