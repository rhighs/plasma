// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type {
  SupercodeRepoSet,
  SupercodeRepoTask,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import type { RepoTransport } from "../model/repoTasks"
import { RepoTasks } from "./RepoTasks"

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
const input = (label: string) => host.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!
const type = (el: HTMLInputElement, value: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, value)
  el.dispatchEvent(new Event("input", { bubbles: true }))
}

function server(failOn?: string) {
  const state = {
    sets: [] as SupercodeRepoSet[],
    tasks: [] as SupercodeRepoTask[],
    setups: [] as Array<boolean | undefined>,
  }
  const t: RepoTransport = {
    projects: async () => [
      { id: "a", canonical: "/src/alpha", sandboxes: [], name: "Alpha" },
      { id: "b", canonical: "/src/beta", sandboxes: [], name: "Beta" },
    ],
    repoSets: async () => state.sets,
    createRepoSet: async (i) => {
      const set = { id: `s${state.sets.length + 1}`, ...i }
      state.sets.push(set)
      return set
    },
    removeRepoSet: async (id) => {
      state.sets = state.sets.filter((s) => s.id !== id)
    },
    startRepoTask: async ({ setID, setup }) => {
      state.setups.push(setup)
      const set = state.sets.find((s) => s.id === setID)!
      if (set.members.some((m) => m.projectID === failOn))
        return { kind: "failed", projectID: failOn!, message: "no space", rolledBack: ["/wt/a"], rollbackFailed: [] }
      const task = {
        id: "t1",
        setID,
        name: set.name,
        members: set.members.map((m) => ({ ...m, directory: `/wt/${m.projectID}` })),
      }
      state.tasks.push(task)
      return { kind: "started", task }
    },
    repoTasks: async () => state.tasks,
    removeRepoTask: async (id) => {
      state.tasks = state.tasks.filter((x) => x.id !== id)
    },
    changes: async (dir) => (dir === "/wt/a" ? ["x.ts"] : []),
  }
  return { t, state }
}

const render = async (t: RepoTransport) => act(async () => root.render(createElement(RepoTasks, { transport: t })))

async function saveSet() {
  await act(async () => type(input("Set name"), "pair"))
  for (const box of host.querySelectorAll<HTMLInputElement>('input[type="checkbox"]'))
    await act(async () => box.click())
  await act(async () => type(input("Branch for Alpha"), "main"))
  await act(async () => button("Save set").click())
}

describe("RepoTasks", () => {
  it("saves a set with per-repo branches, starts a task and shows per-repo status", async () => {
    const { t, state } = server()
    await render(t)
    await saveSet()
    expect(state.sets).toEqual([
      { id: "s1", name: "pair", members: [{ projectID: "a", branch: "main" }, { projectID: "b" }] },
    ])
    await act(async () => button("Start task").click())
    const card = host.querySelector('[aria-label="Task pair"]')!
    expect(card.textContent).toContain("Alpha (main)")
    expect(card.textContent).toContain("1 changed")
    expect(card.textContent).toContain("Beta")
    expect(card.textContent).toContain("clean")
    await act(async () => button("Forget").click())
    expect(host.querySelector('[aria-label="Task pair"]')).toBeNull()
    expect(state.tasks).toEqual([])
  })

  it("shows what was rolled back when a repository fails to set up", async () => {
    const { t, state } = server("b")
    await render(t)
    await saveSet()
    await act(async () => button("Start task").click())
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("Beta failed: no space. 1 worktree rolled back")
    expect(state.tasks).toEqual([])
    expect(host.querySelector('[aria-label="Task pair"]')).toBeNull()
  })

  it("deletes a saved set", async () => {
    const { t, state } = server()
    await render(t)
    await saveSet()
    await act(async () => button("Delete").click())
    expect(state.sets).toEqual([])
    expect(host.textContent).not.toContain("pair")
  })
})
