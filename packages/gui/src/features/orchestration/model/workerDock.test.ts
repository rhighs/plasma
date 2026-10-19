import { describe, expect, it } from "vitest"
import {
  closePane,
  dockLayout,
  dockWindow,
  emptyDock,
  focusWorker,
  openWorker,
  resizePane,
  restoreDock,
  togglePin,
} from "./workerDock"
import { buildWorkerTree, type WorkerSource } from "./workerTree"

const src = (id: string, parentID?: string): WorkerSource => ({
  id,
  ...(parentID ? { parentID } : {}),
  title: id,
  updated: 1,
})
const none = { running: new Set<string>(), approvals: new Set<string>() }
const tree = buildWorkerTree(
  "root",
  [src("root"), src("a", "root"), src("b", "a"), src("c", "b"), src("d", "c"), src("s", "root"), src("t", "a")],
  none,
)!

describe("workerDock", () => {
  it("opens the full lineage under the root and ignores the root and unknown ids", () => {
    expect(openWorker(emptyDock, tree, "c").panes).toEqual(["a", "b", "c"])
    expect(openWorker(emptyDock, tree, "root")).toBe(emptyDock)
    expect(openWorker(emptyDock, tree, "nope")).toBe(emptyDock)
  })

  it("replaces unpinned siblings and retains pinned panes ordered by depth", () => {
    const first = openWorker(emptyDock, tree, "b")
    expect(openWorker(first, tree, "t").panes).toEqual(["a", "t"])
    const pinned = togglePin(first, "b")
    expect(openWorker(pinned, tree, "t").panes).toEqual(["a", "b", "t"])
    expect(openWorker(pinned, tree, "s").panes).toEqual(["s", "b"])
  })

  it("keeps deeper panes when focusing an open ancestor", () => {
    const deep = openWorker(emptyDock, tree, "d")
    expect(openWorker(deep, tree, "b")).toEqual({ ...deep, selected: "b" })
  })

  it("closes panes and moves selection to the last remaining pane", () => {
    const deep = resizePane(togglePin(openWorker(emptyDock, tree, "c"), "c"), "c", 500)
    const next = closePane(deep, "c")
    expect(next).toEqual({ panes: ["a", "b"], pinned: [], widths: {}, selected: "b" })
    expect(closePane(next, "zzz")).toBe(next)
    expect(focusWorker(next, "zzz")).toBe(next)
    expect(focusWorker(next, undefined).selected).toBeUndefined()
  })

  it("windows panes to the cap with the parent of the selection in view", () => {
    const deep = openWorker(emptyDock, tree, "d")
    expect(dockWindow(deep, 3)).toEqual({ visible: ["b", "c", "d"], overflow: ["a"] })
    expect(dockWindow(focusWorker(deep, "a"), 3)).toEqual({ visible: ["a", "b", "c"], overflow: ["d"] })
    expect(dockWindow(focusWorker(deep, "b"), 3)).toEqual({ visible: ["a", "b", "c"], overflow: ["d"] })
    expect(dockWindow(deep, 1)).toEqual({ visible: ["d"], overflow: ["a", "b", "c"] })
    expect(dockWindow(focusWorker(deep, "b"), 1)).toEqual({ visible: ["b"], overflow: ["a", "c", "d"] })
  })

  it("caps by screen width and overlays on narrow screens", () => {
    expect(dockLayout(1800)).toEqual({ cap: 3, overlay: false })
    expect(dockLayout(1100)).toEqual({ cap: 2, overlay: false })
    expect(dockLayout(800)).toEqual({ cap: 1, overlay: false })
    expect(dockLayout(500)).toEqual({ cap: 1, overlay: true })
  })

  it("clamps widths and restores only well-formed persisted state", () => {
    const open = openWorker(emptyDock, tree, "b")
    expect(resizePane(open, "b", 10).widths.b).toBe(240)
    expect(resizePane(open, "b", 99999).widths.b).toBe(960)
    expect(restoreDock("not json")).toBe(emptyDock)
    expect(restoreDock(null)).toBe(emptyDock)
    expect(
      restoreDock(
        JSON.stringify({
          panes: ["a", 1, "a", "b"],
          pinned: ["b", "x"],
          selected: "x",
          widths: { a: 300, x: 1, b: "no" },
        }),
      ),
    ).toEqual({ panes: ["a", "b"], pinned: ["b"], widths: { a: 300 } })
  })
})
