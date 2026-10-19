// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { WorktreeCleanup } from "./WorktreeCleanup"
import type { WorktreeTransport } from "../model/worktreeCleanup"

let host: HTMLDivElement
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const button = (text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === text)!

describe("WorktreeCleanup", () => {
  it("requires explicit confirmation before removing uncommitted work, and cancel removes nothing", async () => {
    const removed: { directory: string; force: boolean }[] = []
    const t: WorktreeTransport = {
      projects: async () => [{ id: "p1", canonical: "/repo", sandboxes: ["/wt/a"] }],
      worktrees: async () => ["/repo", "/wt/a"],
      changes: async () => ["a.ts"],
      sessionCount: async () => 0,
      removeWorktree: async (i) => {
        removed.push({ directory: i.directory, force: i.force })
        return "removed"
      },
    }
    await act(async () => root.render(createElement(WorktreeCleanup, { directory: "/repo", transport: t })))
    expect(host.textContent).toContain("/wt/a")
    await act(async () => button("Remove").click())
    expect(host.querySelector('[role="alertdialog"]')?.textContent).toContain("a.ts")
    expect(removed).toEqual([])
    await act(async () => button("Cancel").click())
    expect(host.querySelector('[role="alertdialog"]')).toBeNull()
    expect(removed).toEqual([])
    await act(async () => button("Remove").click())
    await act(async () => button("Remove anyway").click())
    expect(removed).toEqual([{ directory: "/wt/a", force: true }])
  })
})
