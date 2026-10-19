import { useCallback, useEffect, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import type { SupercodeRepoSet } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { loadRepoTasks, startRepoTask, type RepoTransport, type TaskView } from "../model/repoTasks"

type Loaded = Awaited<ReturnType<typeof loadRepoTasks>>

export function RepoTasks({ transport }: { transport?: RepoTransport }) {
  const [t] = useState(() => transport ?? createSupercodeTransport())
  const [data, setData] = useState<Loaded>({ projects: [], sets: [], tasks: [] })
  const [name, setName] = useState("")
  const [picked, setPicked] = useState<Record<string, string>>({})
  const [runSetup, setRunSetup] = useState(false)
  const [notice, setNotice] = useState("")
  const [error, setError] = useState("")

  const load = useCallback(async () => {
    try {
      setData(await loadRepoTasks(t))
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load repository sets")
    }
  }, [t])

  useEffect(() => {
    void load()
  }, [load])

  const run = async (fn: () => Promise<void>) => {
    setError("")
    setNotice("")
    try {
      await fn()
      await load()
    } catch (err) {
      setError(err instanceof Error ? err.message : "Request failed")
    }
  }

  const create = () =>
    run(async () => {
      await t.createRepoSet({
        name: name.trim(),
        members: Object.entries(picked).map(([projectID, branch]) => ({
          projectID,
          ...(branch.trim() ? { branch: branch.trim() } : {}),
        })),
      })
      setName("")
      setPicked({})
    })

  const start = (set: SupercodeRepoSet) =>
    run(async () => {
      const res = await startRepoTask(t, set.id, undefined, runSetup)
      if (res.kind === "started") return setNotice(`Started ${res.task.name}`)
      const undone = `${res.rolledBack.length} worktree${res.rolledBack.length === 1 ? "" : "s"} rolled back`
      const left = res.rollbackFailed.length ? `; could not remove ${res.rollbackFailed.join(", ")}` : ""
      setError(`${res.name} failed: ${res.message}. ${undone}${left}.`)
    })

  const toggle = (id: string, on: boolean) =>
    setPicked((cur) => {
      const { [id]: _, ...rest } = cur
      return on ? { ...rest, [id]: "" } : rest
    })

  return (
    <section aria-label="Repository sets" className="space-y-3 rounded-xl border border-content/10 p-4 text-[12px]">
      <h3 className="font-medium text-content">Repository sets</h3>
      {error ? (
        <p role="alert" className="text-red-400">
          {error}
        </p>
      ) : null}
      {notice ? <p role="status">{notice}</p> : null}
      <label className="flex items-center gap-2">
        <input type="checkbox" checked={runSetup} onChange={(e) => setRunSetup(e.target.checked)} />
        Run each repository's setup command in new worktrees
      </label>
      <ul className="space-y-1">
        {data.sets.map((set) => (
          <li key={set.id} className="flex items-center justify-between gap-3">
            <span className="truncate text-content">
              {set.name}
              <span className="text-content/55">
                {" "}
                {set.members
                  .map((m) => data.projects.find((p) => p.id === m.projectID)?.name ?? m.projectID)
                  .join(", ")}
              </span>
            </span>
            <span className="flex gap-3">
              <SecondaryButton onClick={() => void start(set)}>Start task</SecondaryButton>
              <SecondaryButton onClick={() => void run(() => t.removeRepoSet(set.id))}>Delete</SecondaryButton>
            </span>
          </li>
        ))}
      </ul>
      <div className="space-y-2">
        <input
          aria-label="Set name"
          className="w-full rounded border border-content/10 bg-transparent px-2 py-1"
          value={name}
          placeholder="New set name"
          onChange={(e) => setName(e.target.value)}
        />
        {data.projects.map((p) => (
          <div key={p.id} className="flex items-center gap-2">
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={p.id in picked} onChange={(e) => toggle(p.id, e.target.checked)} />
              {p.name ?? p.canonical}
            </label>
            {p.id in picked ? (
              <input
                aria-label={`Branch for ${p.name ?? p.canonical}`}
                className="rounded border border-content/10 bg-transparent px-2 py-0.5"
                value={picked[p.id]}
                placeholder="branch (optional)"
                onChange={(e) => setPicked((cur) => ({ ...cur, [p.id]: e.target.value }))}
              />
            ) : null}
          </div>
        ))}
        <SecondaryButton onClick={() => void create()}>Save set</SecondaryButton>
      </div>
      {data.tasks.map((task) => (
        <TaskCard key={task.id} task={task} onForget={() => void run(() => t.removeRepoTask(task.id))} />
      ))}
    </section>
  )
}

function TaskCard({ task, onForget }: { task: TaskView; onForget: () => void }) {
  return (
    <article aria-label={`Task ${task.name}`} className="space-y-1 rounded-lg border border-content/10 p-3">
      <div className="flex items-center justify-between">
        <h4 className="font-medium text-content">{task.name}</h4>
        <SecondaryButton onClick={onForget}>Forget</SecondaryButton>
      </div>
      <ul className="space-y-1">
        {task.repos.map((r) => (
          <li key={r.directory} className="flex items-center justify-between gap-3">
            <span className="truncate" title={r.directory}>
              {r.name}
              {r.branch ? ` (${r.branch})` : ""}
            </span>
            <span className="text-content/55">
              {r.files === null ? "status unavailable" : r.files.length ? `${r.files.length} changed` : "clean"}
            </span>
          </li>
        ))}
      </ul>
    </article>
  )
}
