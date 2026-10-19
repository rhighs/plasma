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

const type = (label: string, value: string) => {
  const input = host.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value)
  input.dispatchEvent(new Event("input", { bubbles: true }))
}

const button = (text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === text)!

describe("WorktreeCleanup", () => {
  it("requires a typed confirmation before removing uncommitted work, and cancel removes nothing", async () => {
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
    expect(button("Remove anyway").disabled).toBe(true)
    await act(async () => button("Remove anyway").click())
    expect(removed).toEqual([])
    await act(async () => type("Confirmation", "wrong"))
    expect(button("Remove anyway").disabled).toBe(true)
    await act(async () => type("Confirmation", "a"))
    expect(button("Remove anyway").disabled).toBe(false)
    await act(async () => button("Remove anyway").click())
    expect(removed).toEqual([{ directory: "/wt/a", force: true }])
  })
})
