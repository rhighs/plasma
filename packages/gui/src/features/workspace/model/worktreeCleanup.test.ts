import { describe, expect, it } from "vitest"
import { cleanupWorktree, confirmPhrase, inspectWorktrees, type WorktreeTransport } from "./worktreeCleanup"

function server(init: { changes?: Record<string, string[] | Error>; sessions?: Record<string, number> } = {}) {
  const state = {
    dirs: ["/repo", "/wt/a", "/wt/b"],
    changes: init.changes ?? {},
    sessions: init.sessions ?? {},
    calls: [] as { directory: string; force: boolean }[],
  }
  const t: WorktreeTransport = {
    projects: async () => [{ id: "p1", canonical: "/repo", sandboxes: ["/wt/a", "/wt/b"] }],
    worktrees: async () => state.dirs,
    changes: async (d) => {
      const c = state.changes[d] ?? []
      if (c instanceof Error) throw c
      return c
    },
    sessionCount: async (d) => state.sessions[d] ?? 0,
    removeWorktree: async (i) => {
      state.calls.push({ directory: i.directory, force: i.force })
      const c = state.changes[i.directory]
      if (!i.force && Array.isArray(c) && c.length) return "force-required"
      state.dirs = state.dirs.filter((d) => d !== i.directory)
      return "removed"
    },
  }
  return { t, state }
}

describe("worktree cleanup", () => {
  it("lists non-root worktrees with dirty, session and unknown state", async () => {
    const { t } = server({ changes: { "/wt/a": ["x.ts"], "/wt/b": new Error("gone") }, sessions: { "/wt/a": 1 } })
    const res = await inspectWorktrees(t, "/wt/a")
    expect(res.projectID).toBe("p1")
    expect(res.rows.map((r) => [r.directory, r.reasons])).toEqual([
      ["/wt/a", ["dirty", "sessions"]],
      ["/wt/b", ["unknown"]],
    ])
  })

  it("removes a clean worktree without force", async () => {
    const { t, state } = server()
    expect(await cleanupWorktree(t, "p1", "/wt/a")).toEqual({ kind: "removed" })
    expect(state.calls).toEqual([{ directory: "/wt/a", force: false }])
  })

  it("never removes dirty work without confirmation", async () => {
    const { t, state } = server({ changes: { "/wt/a": ["x.ts"] } })
    expect((await cleanupWorktree(t, "p1", "/wt/a")).kind).toBe("confirm")
    expect(state.calls).toEqual([])
    expect(state.dirs).toContain("/wt/a")
  })

  it("treats unreadable state as unsafe", async () => {
    const { t, state } = server({ changes: { "/wt/a": new Error("stale metadata") } })
    expect((await cleanupWorktree(t, "p1", "/wt/a")).kind).toBe("confirm")
    expect(state.calls).toEqual([])
  })

  it("forces only after the shown reasons are confirmed and the name is typed", async () => {
    const { t, state } = server({ changes: { "/wt/a": ["x.ts"] } })
    expect((await cleanupWorktree(t, "p1", "/wt/a", ["dirty"])).kind).toBe("confirm")
    expect((await cleanupWorktree(t, "p1", "/wt/a", ["dirty"], "wt/a")).kind).toBe("confirm")
    expect((await cleanupWorktree(t, "p1", "/wt/a", ["dirty"], "A")).kind).toBe("confirm")
    expect(state.calls).toEqual([])
    expect(await cleanupWorktree(t, "p1", "/wt/a", ["dirty"], "a")).toEqual({ kind: "removed" })
    expect(state.calls).toEqual([{ directory: "/wt/a", force: true }])
  })

  it("derives the phrase from the last path segment on either separator", () => {
    expect(confirmPhrase("/wt/feature-x/")).toBe("feature-x")
    expect(confirmPhrase("C:\\wt\\feature-x")).toBe("feature-x")
  })

  it("re-asks when state changed after confirmation", async () => {
    const { t, state } = server({ changes: { "/wt/a": ["x.ts"] }, sessions: { "/wt/a": 2 } })
    expect((await cleanupWorktree(t, "p1", "/wt/a", ["dirty"], "a")).kind).toBe("confirm")
    expect(state.calls).toEqual([])
  })

  it("asks for confirmation when the server requires force for a worktree that looked clean", async () => {
    const { t, state } = server()
    t.removeWorktree = async (i) => {
      state.calls.push({ directory: i.directory, force: i.force })
      return i.force ? "removed" : "force-required"
    }
    const res = await cleanupWorktree(t, "p1", "/wt/a")
    expect(res.kind === "confirm" && res.row.reasons).toEqual(["dirty"])
    expect(state.calls).toEqual([{ directory: "/wt/a", force: false }])
    if (res.kind !== "confirm") return
    expect(await cleanupWorktree(t, "p1", "/wt/a", res.row.reasons, "a")).toEqual({ kind: "removed" })
    expect(state.calls[1]).toEqual({ directory: "/wt/a", force: true })
  })
})
