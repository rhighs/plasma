// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it } from "vitest"
import { createWorkerTreeStore, type WorkerSnapshotSource } from "../model/workerTreeStore"
import type { WorkerNode, WorkerSource } from "../model/workerTree"
import { WorkerBreadcrumbs, WorkerTree } from "./WorkerTree"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const src = (id: string, parentID?: string, over: Partial<WorkerSource> = {}): WorkerSource => ({
  id,
  ...(parentID ? { parentID } : {}),
  title: id,
  updated: 1,
  ...over,
})

const base: WorkerSnapshotSource = {
  sources: [src("root"), src("child", "root"), src("grand", "child"), src("great", "grand"), src("sib", "root")],
  running: [],
  approvals: [],
}

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  localStorage.clear()
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

async function mount(cur: { snap: WorkerSnapshotSource | null | Error }, selected?: string, picks: string[] = []) {
  const store = createWorkerTreeStore(async () => {
    if (cur.snap instanceof Error) throw cur.snap
    return cur.snap
  }, "root")
  await act(async () => {
    root.render(
      createElement(WorkerTree, {
        rootID: "root",
        store,
        selectedID: selected,
        onSelect: (node: WorkerNode) => void picks.push(node.id),
      }),
    )
  })
  return store
}

const item = (id: string) => host.querySelector<HTMLElement>(`[data-worker="${id}"]`)
const ids = () => [...host.querySelectorAll("[data-worker]")].map((el) => el.getAttribute("data-worker"))
const key = (id: string, k: string) =>
  act(async () => {
    item(id)!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }))
  })

describe("WorkerTree", () => {
  it("renders the real hierarchy with levels and selected ancestry", async () => {
    await mount({ snap: base }, "great")
    expect(ids()).toEqual(["root", "child", "grand", "great", "sib"])
    expect(item("great")!.getAttribute("aria-level")).toBe("4")
    expect(item("great")!.getAttribute("aria-selected")).toBe("true")
    expect(item("grand")!.getAttribute("data-lineage")).toBe("true")
    expect(item("sib")!.getAttribute("data-lineage")).toBe("false")
  })

  it("navigates by keyboard: collapse, expand, descend, select", async () => {
    const picks: string[] = []
    await mount({ snap: base }, undefined, picks)
    await key("child", "ArrowLeft")
    expect(ids()).toEqual(["root", "child", "sib"])
    expect(item("child")!.getAttribute("aria-expanded")).toBe("false")
    await key("child", "ArrowRight")
    expect(ids()).toContain("grand")
    await key("child", "ArrowRight")
    expect(document.activeElement).toBe(item("grand"))
    await key("grand", "ArrowDown")
    expect(document.activeElement).toBe(item("great"))
    await key("great", "ArrowLeft")
    expect(document.activeElement).toBe(item("grand"))
    await key("grand", "Enter")
    expect(picks).toEqual(["grand"])
  })

  it("restores collapsed branches after a remount and ignores deleted ids", async () => {
    await mount({ snap: base })
    await key("child", "ArrowLeft")
    await act(async () => root.unmount())
    root = createRoot(host)
    await mount({ snap: { ...base, sources: base.sources.filter((s) => s.id !== "sib") } })
    expect(ids()).toEqual(["root", "child"])
  })

  it("surfaces approvals and unread inside collapsed branches and in the status", async () => {
    await mount({ snap: { ...base, approvals: ["great"], running: ["sib"] } })
    await key("child", "ArrowLeft")
    expect(ids()).toContain("great")
    expect(item("great")!.getAttribute("data-status")).toBe("approval")
    expect(item("sib")!.getAttribute("data-status")).toBe("running")
    const unread: WorkerSnapshotSource = {
      ...base,
      sources: [...base.sources.slice(0, 4), src("sib", "root", { idle: 4 })],
    }
    await act(async () => root.unmount())
    root = createRoot(host)
    await mount({ snap: unread }, "sib")
    expect(item("sib")!.getAttribute("data-unread")).toBe("false")
    await act(async () => root.unmount())
    root = createRoot(host)
    await mount({ snap: unread })
    expect(item("sib")!.getAttribute("data-unread")).toBe("true")
  })

  it("shows reconnect state with the last tree, then a missing session", async () => {
    const cur: { snap: WorkerSnapshotSource | null | Error } = { snap: base }
    const store = await mount(cur)
    cur.snap = new Error("offline")
    await act(async () => store.refresh())
    expect(host.querySelector("[role=status]")!.textContent).toContain("Reconnecting")
    expect(ids()).toHaveLength(5)
    cur.snap = null
    await act(async () => store.refresh())
    expect(host.querySelector("[role=alert]")!.textContent).toContain("no longer available")
    expect(ids()).toEqual([])
  })

  it("adds a new descendant on refresh without duplicating rows", async () => {
    const cur: { snap: WorkerSnapshotSource | null | Error } = { snap: base }
    const store = await mount(cur)
    cur.snap = { ...base, sources: [...base.sources, src("late", "great")] }
    await act(async () => store.refresh())
    await act(async () => store.refresh())
    expect(ids()).toEqual(["root", "child", "grand", "great", "late", "sib"])
  })
})

describe("WorkerBreadcrumbs", () => {
  it("collapses older ancestors into a back control and navigates the chain", async () => {
    const store = createWorkerTreeStore(async () => base, "root")
    await store.refresh()
    const picks: string[] = []
    await act(async () => {
      root.render(
        createElement(WorkerBreadcrumbs, {
          tree: store.get().tree!,
          selectedID: "great",
          maxPanes: 2,
          onSelect: (node: WorkerNode) => void picks.push(node.id),
        }),
      )
    })
    const buttons = [...host.querySelectorAll("button")]
    expect(buttons.map((b) => b.textContent)).toEqual(["... 2 above", "grand", "great"])
    await act(async () => buttons[0]!.click())
    expect(picks).toEqual(["child"])
  })
})
