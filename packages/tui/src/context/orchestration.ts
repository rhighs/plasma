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
const UNSETTLED = new Set<WorkflowRun["status"]>([...RUNNING, "paused"])

/** The run a session is executing right now, if any. */
export const activeRun = (sessionID: string) => state.runs[sessionID]?.find((run) => RUNNING.has(run.status))

/** The run holding the session, else the newest one. */
export const currentRun = (sessionID: string) =>
  state.runs[sessionID]?.find((run) => UNSETTLED.has(run.status)) ?? state.runs[sessionID]?.[0]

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
/** Files a task under the root session whose list already holds the task that started its parent session. */
export const upsertTask = (task: TaskInfo) => {
  const key =
    Object.keys(state.tasks).find((id) => state.tasks[id]?.some((item) => item.sessionID === task.parentID)) ??
    task.parentID
  setState("tasks", key, (list) => upsert(list, task, false))
}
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
