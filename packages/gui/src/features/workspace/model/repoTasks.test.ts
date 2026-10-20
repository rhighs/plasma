import { describe, expect, it } from "vitest"
import type {
  SupercodeRepoSet,
  SupercodeRepoTask,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { loadRepoTasks, startRepoTask, type RepoTransport } from "./repoTasks"

function server(opts: { failOn?: string; dirty?: Record<string, string[] | Error> } = {}) {
  const state = { sets: [] as SupercodeRepoSet[], tasks: [] as SupercodeRepoTask[], created: [] as string[] }
  const t: RepoTransport = {
    projects: async () => [
      { id: "a", canonical: "/src/alpha", sandboxes: [], name: "Alpha" },
      { id: "b", canonical: "/src/beta", sandboxes: [] },
    ],
    repoSets: async () => state.sets,
    createRepoSet: async (input) => {
      const set = { id: `s${state.sets.length + 1}`, ...input }
      state.sets.push(set)
      return set
    },
    removeRepoSet: async (id) => {
      state.sets = state.sets.filter((s) => s.id !== id)
    },
    startRepoTask: async ({ setID, name }) => {
      const set = state.sets.find((s) => s.id === setID)
      if (!set) throw new Error("Repository set not found")
      const made: SupercodeRepoTask["members"] = []
      for (const m of set.members) {
        if (m.projectID === opts.failOn)
          return {
            kind: "failed",
            projectID: m.projectID,
            message: "boom",
            rolledBack: made.map((x) => x.directory),
            rollbackFailed: [],
          }
        made.push({ ...m, directory: `/wt/${name ?? set.name}/${m.projectID}` })
      }
      const task = { id: `t${state.tasks.length + 1}`, setID, name: name ?? set.name, members: made }
      state.tasks.push(task)
      return { kind: "started", task }
    },
    repoTasks: async () => state.tasks,
    removeRepoTask: async (id) => {
      state.tasks = state.tasks.filter((x) => x.id !== id)
    },
    changes: async (dir) => {
      const c = opts.dirty?.[dir] ?? []
      if (c instanceof Error) throw c
      return c
    },
  }
  return { t, state }
}

describe("repo tasks", () => {
  it("groups per-repo status under one task without merging identities", async () => {
    const { t } = server({ dirty: { "/wt/feat/a": ["x.ts", "y.ts"], "/wt/feat/b": new Error("gone") } })
    const set = await t.createRepoSet({
      name: "pair",
      members: [{ projectID: "a", branch: "main" }, { projectID: "b" }],
    })
    const res = await startRepoTask(t, set.id, "feat")
    expect(res.kind).toBe("started")
    const { tasks } = await loadRepoTasks(t)
    expect(tasks).toEqual([
      {
        id: "t1",
        setID: set.id,
        name: "feat",
        repos: [
          { projectID: "a", name: "Alpha", directory: "/wt/feat/a", branch: "main", files: ["x.ts", "y.ts"] },
          { projectID: "b", name: "beta", directory: "/wt/feat/b", files: null },
        ],
      },
    ])
  })

  it("reports a partial setup failure with the repo that failed and what was rolled back", async () => {
    const { t, state } = server({ failOn: "b" })
    const set = await t.createRepoSet({ name: "pair", members: [{ projectID: "a" }, { projectID: "b" }] })
    expect(await startRepoTask(t, set.id, "feat")).toEqual({
      kind: "failed",
      name: "beta",
      message: "boom",
      rolledBack: ["/wt/feat/a"],
      rollbackFailed: [],
    })
    expect((await loadRepoTasks(t)).tasks).toEqual([])
    expect(state.tasks).toEqual([])
  })

  it("survives a reload: sets and tasks come back from the server, not local state", async () => {
    const { t } = server()
    const set = await t.createRepoSet({ name: "pair", members: [{ projectID: "a" }] })
    await startRepoTask(t, set.id)
    const again = await loadRepoTasks(t)
    expect(again.sets.map((s) => s.id)).toEqual([set.id])
    expect(again.tasks.map((x) => x.name)).toEqual(["pair"])
  })

  it("surfaces an unknown set as an error", async () => {
    const { t } = server()
    await expect(startRepoTask(t, "nope")).rejects.toThrow("Repository set not found")
  })
})
