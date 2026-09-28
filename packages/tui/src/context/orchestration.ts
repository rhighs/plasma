import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import { createStore, produce } from "solid-js/store"

type State = {
  runs: Record<string, WorkflowRun[] | undefined>
  tasks: Record<string, TaskInfo[] | undefined>
  steps: Record<string, WorkflowStep[] | undefined>
}

const [state, setState] = createStore<State>({ runs: {}, tasks: {}, steps: {} })

export const orchestration = state

const RUNNING = new Set<WorkflowRun["status"]>(["queued", "running", "waiting"])

/** The run a session is executing right now, if any. */
export const activeRun = (sessionID: string) => state.runs[sessionID]?.find((run) => RUNNING.has(run.status))

/** The newest run a session owns that is not finished for good. */
export const currentRun = (sessionID: string) =>
  state.runs[sessionID]?.find((run) => run.status !== "completed" && run.status !== "cancelled") ??
  state.runs[sessionID]?.[0]

const upsert = <T extends { id: string }>(list: T[] | undefined, item: T, newestFirst: boolean) => {
  const items = list ? [...list] : []
  const index = items.findIndex((entry) => entry.id === item.id)
  if (index >= 0) items[index] = item
  else if (newestFirst) items.unshift(item)
  else items.push(item)
  return items
}

export const setRuns = (sessionID: string, runs: WorkflowRun[]) => setState("runs", sessionID, runs)
export const setTasks = (sessionID: string, tasks: TaskInfo[]) => setState("tasks", sessionID, tasks)
export const setSteps = (runID: string, steps: WorkflowStep[]) => setState("steps", runID, steps)

export const upsertRun = (run: WorkflowRun) => setState("runs", run.sessionID, (list) => upsert(list, run, true))
export const upsertTask = (task: TaskInfo) => setState("tasks", task.parentID, (list) => upsert(list, task, false))
export const upsertStep = (step: WorkflowStep) =>
  setState(
    produce((draft) => {
      const list = draft.steps[step.runID] ?? []
      const index = list.findIndex((entry) => entry.id === step.id)
      if (index >= 0) list[index] = step
      else list.push(step)
      draft.steps[step.runID] = list
    }),
  )
