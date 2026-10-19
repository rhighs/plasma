import { describe, expect, it } from "vitest"
import {
  buildWorkerTree,
  flattenWorkerTree,
  lastActiveWorker,
  maxVisiblePanes,
  paneChain,
  restoreWorkerView,
  toggleWorker,
  workerCount,
  workerLineage,
  type WorkerSource,
} from "./workerTree"
import { createWorkerTreeStore, type WorkerSnapshotSource } from "./workerTreeStore"

const src = (id: string, parentID: string | undefined, over: Partial<WorkerSource> = {}): WorkerSource => ({
  id,
  ...(parentID ? { parentID } : {}),
  title: id,
  updated: 1,
  ...over,
})

const none = { running: new Set<string>(), approvals: new Set<string>() }
const chain = [src("root", undefined), src("child", "root"), src("grand", "child"), src("great", "grand")]

describe("workerTree", () => {
  it("builds root, child, grandchild and further descendant from parent links", () => {
    const tree = buildWorkerTree("root", chain, none)!
    expect(workerCount(tree)).toBe(4)
    expect(workerLineage(tree, "great").map((n) => [n.id, n.depth])).toEqual([
      ["root", 0],
      ["child", 1],
      ["grand", 2],
      ["great", 3],
    ])
  })

  it("ignores orphans, cycles and archived sessions instead of fabricating nodes", () => {
    const tree = buildWorkerTree(
      "root",
      [...chain, src("orphan", "gone"), src("loop", "loop"), src("old", "root", { archived: 5 })],
      none,
    )!
    expect(workerCount(tree)).toBe(4)
    expect(buildWorkerTree("missing", chain, none)).toBeUndefined()
  })

  it("derives status, unread and approval from live state", () => {
    const tree = buildWorkerTree(
      "root",
      [
        src("root", undefined),
        src("a", "root", { idle: 10, viewed: 5, outcome: "succeeded" }),
        src("b", "root", { idle: 10, viewed: 10, outcome: "failed" }),
        src("c", "root"),
        src("d", "root", { outcome: "interrupted" }),
      ],
      { running: new Set(["c"]), approvals: new Set(["d"]) },
    )!
    const by = Object.fromEntries(tree.children.map((n) => [n.id, n]))
    expect([by.a!.status, by.a!.unread]).toEqual(["done", true])
    expect([by.b!.status, by.b!.unread]).toEqual(["failed", false])
    expect(by.c!.status).toBe("running")
    expect(by.d!.status).toBe("approval")
  })

  it("keeps the selected lineage, approvals and last active agent visible under collapsed branches", () => {
    const tree = buildWorkerTree("root", [...chain, src("other", "root"), src("deep", "other", { updated: 9 })], {
      running: new Set(["great"]),
      approvals: new Set(),
    })!
    const collapsed = { collapsed: ["root", "child", "grand", "other"] }
    expect(lastActiveWorker(tree)!.id).toBe("great")
    expect(flattenWorkerTree(tree, collapsed).map((r) => r.node.id)).toEqual([
      "root",
      "child",
      "grand",
      "great",
      "other",
    ])
    expect(flattenWorkerTree(tree, collapsed, "deep").map((r) => r.node.id)).toContain("deep")
    const approved = buildWorkerTree("root", [...chain, src("other", "root"), src("deep", "other")], {
      running: new Set(),
      approvals: new Set(["deep"]),
    })!
    expect(flattenWorkerTree(approved, collapsed).map((r) => r.node.id)).toContain("deep")
  })

  it("reports hidden activity on a collapsed branch", () => {
    const tree = buildWorkerTree("root", chain, none)!
    const idle = flattenWorkerTree(tree, { collapsed: ["child"] })
    expect(idle.map((r) => r.node.id)).toEqual(["root", "child"])
    const live = buildWorkerTree("root", [...chain, src("x", "child", { idle: 3 })], none)!
    expect(flattenWorkerTree(live, { collapsed: ["child"] }).find((r) => r.node.id === "child")!.rollup.unread).toBe(1)
  })

  it("collapses older ancestors when panes overflow and always keeps one pane", () => {
    const tree = buildWorkerTree("root", chain, none)!
    const c = paneChain(tree, "great", 2)
    expect(c.hidden.map((n) => n.id)).toEqual(["root", "child"])
    expect(c.visible.map((n) => n.id)).toEqual(["grand", "great"])
    expect(paneChain(tree, "great", 0).visible.map((n) => n.id)).toEqual(["great"])
    expect(paneChain(tree, "child", 5).hidden).toEqual([])
    expect(maxVisiblePanes(500, 360)).toBe(1)
    expect(maxVisiblePanes(1500, 360)).toBe(4)
  })

  it("restores a saved layout and drops sessions that no longer exist", () => {
    const tree = buildWorkerTree("root", chain, none)!
    const saved = JSON.stringify(toggleWorker({ collapsed: [] }, "child", true))
    expect(restoreWorkerView(saved, tree)).toEqual({ collapsed: ["child"] })
    expect(restoreWorkerView(JSON.stringify({ collapsed: ["gone", 4, "grand"] }), tree)).toEqual({
      collapsed: ["grand"],
    })
    expect(restoreWorkerView("not json", tree)).toEqual({ collapsed: [] })
    expect(restoreWorkerView(null, tree)).toEqual({ collapsed: [] })
    expect(toggleWorker({ collapsed: ["child"] }, "child", false)).toEqual({ collapsed: [] })
  })
})

describe("workerTreeStore", () => {
  const snap = (over: Partial<WorkerSnapshotSource> = {}): WorkerSnapshotSource => ({
    sources: chain,
    running: [],
    approvals: [],
    ...over,
  })

  it("picks up new descendants and status changes without duplicating nodes", async () => {
    let cur = snap()
    const store = createWorkerTreeStore(async () => cur, "root")
    await store.refresh()
    expect(workerCount(store.get().tree!)).toBe(4)
    cur = snap({ sources: [...chain, src("late", "great")], running: ["late"], approvals: ["child"] })
    await store.refresh()
    await store.refresh()
    const tree = store.get().tree!
    expect(workerCount(tree)).toBe(5)
    expect(workerLineage(tree, "late").at(-1)!.status).toBe("running")
    expect(workerLineage(tree, "child").at(-1)!.status).toBe("approval")
  })

  it("keeps the last tree marked stale while disconnected and recovers on reconnect", async () => {
    let fail = false
    const store = createWorkerTreeStore(async () => {
      if (fail) throw new Error("offline")
      return snap()
    }, "root")
    await store.refresh()
    fail = true
    await store.refresh()
    expect(store.get()).toMatchObject({ status: "ready", stale: true, error: "offline" })
    expect(workerCount(store.get().tree!)).toBe(4)
    fail = false
    await store.refresh()
    expect(store.get().stale).toBe(false)
    expect(store.get().error).toBeUndefined()
  })

  it("reports a deleted or inaccessible root as missing and notifies subscribers", async () => {
    let gone = false
    const store = createWorkerTreeStore(async () => (gone ? null : snap()), "root")
    let calls = 0
    const off = store.subscribe(() => calls++)
    await store.refresh()
    gone = true
    await store.refresh()
    expect(store.get()).toEqual({ status: "missing", stale: false })
    off()
    const before = calls
    await store.refresh()
    expect(calls).toBe(before)
  })

  it("coalesces concurrent refreshes into one request", async () => {
    let n = 0
    const store = createWorkerTreeStore(async () => (n++, snap()), "root")
    await Promise.all([store.refresh(), store.refresh(), store.refresh()])
    expect(n).toBe(1)
  })
})
