// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { CreateTransport } from "../model/worktreeCreate"
import { WorktreeCreate } from "./WorktreeCreate"

let host: HTMLDivElement
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  )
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
const field = <T extends HTMLElement>(label: string) => host.querySelector<T>(`[aria-label="${label}"]`)!
const type = (el: HTMLInputElement, value: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, value)
  el.dispatchEvent(new Event("input", { bubbles: true }))
}

function server(setup?: string) {
  const calls: Parameters<CreateTransport["createWorktree"]>[0][] = []
  const state = { setup }
  const t: CreateTransport = {
    projects: async () => [
      { id: "p1", canonical: "/repo", sandboxes: [], ...(state.setup ? { setup: state.setup } : {}) },
    ],
    branches: async () => ["main", "dev"],
    createWorktree: async (i) => {
      calls.push(i)
      return `${i.directory ?? "/default"}/${i.name ?? "gen"}`
    },
    setSetupCommand: async (_, command) => {
      state.setup = command
    },
  }
  return { t, calls, state }
}

describe("WorktreeCreate", () => {
  it("sends the chosen base branch, location and name, and skips setup unless approved", async () => {
    const { t, calls } = server("pnpm install")
    await act(async () => root.render(createElement(WorktreeCreate, { directory: "/repo", transport: t })))
    await act(async () => host.querySelector<HTMLButtonElement>('[aria-label^="Base branch:"]')!.click())
    const options = [...document.body.querySelectorAll<HTMLElement>('[role="option"]')]
    expect(options.map((o) => o.textContent)).toEqual(["Current HEAD", "main", "dev"])
    await act(async () => options[2].click())
    await act(async () => type(field("Location"), "/trees"))
    await act(async () => type(field("Name"), "task-1"))
    await act(async () => button("Create worktree").click())
    expect(calls).toEqual([
      { projectID: "p1", from: "/repo", branch: "dev", directory: "/trees", name: "task-1", setup: false },
    ])
    expect(host.querySelector('[role="status"]')?.textContent).toBe("Created /trees/task-1")

    await act(async () => host.querySelector<HTMLInputElement>('input[type="checkbox"]')!.click())
    await act(async () => button("Create worktree").click())
    expect(calls[1]?.setup).toBe(true)
    expect(host.querySelector('[role="status"]')?.textContent).toContain("ran the setup command")
  })

  it("never runs setup when the project has none, and saves an edited command without running it", async () => {
    const { t, calls, state } = server()
    await act(async () => root.render(createElement(WorktreeCreate, { directory: "/repo", transport: t })))
    expect(host.querySelector('input[type="checkbox"]')).toBeNull()
    await act(async () => button("Create worktree").click())
    expect(calls[0]?.setup).toBe(false)
    await act(async () => type(field("Setup command"), " make deps "))
    await act(async () => button("Save setup command").click())
    expect(state.setup).toBe("make deps")
    expect(calls).toHaveLength(1)
    expect(host.querySelector('input[type="checkbox"]')).not.toBeNull()
  })

  it("renders nothing for a directory outside any project", async () => {
    const { t } = server()
    await act(async () => root.render(createElement(WorktreeCreate, { directory: "/elsewhere", transport: t })))
    expect(host.innerHTML).toBe("")
  })
})
