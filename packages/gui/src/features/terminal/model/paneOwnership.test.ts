import { describe, expect, it } from "vitest"
import {
  PANE_TTL_MS,
  beatPane,
  claimPane,
  detachPane,
  focusPane,
  live,
  loadPanes,
  reclaimable,
  redockPane,
  releasePane,
  savePanes,
  type PaneRegistry,
  type PaneStore,
} from "./paneOwnership"

const pane = { ptyID: "pty_1", sessionID: "ses_1" }

function memory(): PaneStore & { raw: string | null } {
  const s = { raw: null as string | null, read: () => s.raw, write: (v: string) => void (s.raw = v) }
  return s
}

const must = (r: ReturnType<typeof claimPane>) => {
  if (!r.ok) throw new Error("expected claim")
  return r.reg
}

describe("pane ownership", () => {
  it("rejects a second live owner and allows takeover once the first stops beating", () => {
    const first = must(claimPane({}, pane, "w1", 1000))
    const denied = claimPane(first, pane, "w2", 1000 + PANE_TTL_MS - 1)
    expect(denied).toEqual({ ok: false, owner: "w1" })
    const taken = must(claimPane(first, pane, "w2", 1000 + PANE_TTL_MS))
    expect(taken[pane.ptyID]?.owner).toBe("w2")
  })

  it("keeps a claim by the same owner idempotent and keeps focus", () => {
    const reg = focusPane(must(claimPane({}, pane, "w1", 1)), pane.ptyID, "w1")
    expect(must(claimPane(reg, pane, "w1", 2))[pane.ptyID]).toMatchObject({ owner: "w1", focused: true, beat: 2 })
  })

  it("transfers to a pop-out only from the current owner", () => {
    const reg = must(claimPane({}, pane, "home", 1))
    expect(detachPane(reg, pane.ptyID, "stranger", "pop", 2)).toEqual({ ok: false, owner: "home" })
    const next = must(detachPane(reg, pane.ptyID, "home", "pop", 2))
    expect(next[pane.ptyID]).toMatchObject({ state: "detached", owner: "pop", focused: false })
    expect(claimPane(next, pane, "home", 3)).toEqual({ ok: false, owner: "pop" })
  })

  it("re-docks to the home window even while the pop-out is alive", () => {
    const detached = must(detachPane(must(claimPane({}, pane, "home", 1)), pane.ptyID, "home", "pop", 2))
    const back = redockPane(detached, pane.ptyID, "home", 3)
    expect(back[pane.ptyID]).toMatchObject({ state: "docked", owner: "home" })
    expect(beatPane(back, pane.ptyID, "pop", 4)).toBe(back)
    expect(releasePane(back, pane.ptyID, "pop")).toBe(back)
  })

  it("frees a pane when its owner closes and flags a dead pop-out as reclaimable", () => {
    const detached = must(detachPane(must(claimPane({}, pane, "home", 1)), pane.ptyID, "home", "pop", 2))
    expect(reclaimable(detached, 2 + PANE_TTL_MS - 1)).toEqual([])
    expect(reclaimable(detached, 2 + PANE_TTL_MS).map((e) => e.ptyID)).toEqual([pane.ptyID])
    const closed = releasePane(detached, pane.ptyID, "pop")
    expect(closed[pane.ptyID]).toMatchObject({ owner: null, state: "docked" })
    expect(live(closed[pane.ptyID], 3)).toBe(false)
    expect(claimPane(closed, pane, "home", 3).ok).toBe(true)
  })

  it("restores layout, ownership and focus from storage after a restart and drops corrupt entries", () => {
    const store = memory()
    let reg: PaneRegistry = must(claimPane({}, pane, "w1", 5))
    reg = focusPane(reg, pane.ptyID, "w1")
    savePanes(store, reg)
    expect(loadPanes(store)).toEqual(reg)
    store.raw = JSON.stringify({ ...reg, bad: { ptyID: 1 } })
    expect(Object.keys(loadPanes(store))).toEqual([pane.ptyID])
    store.raw = "{not json"
    expect(loadPanes(store)).toEqual({})
  })
})
