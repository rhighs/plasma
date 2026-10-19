import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import { clock, GLYPH, type Mark } from "./format"

export type Stage = {
  key: string
  name: string
  mark: Mark
  paused: boolean
  done: number
  total: number
  start?: number
  end?: number
  steps: WorkflowStep[]
  units: WorkflowStep[]
  tasks: TaskInfo[]
}

const PLANS: Record<string, readonly string[]> = {
  ultra: ["plan", "explore", "implement", "verify", "review", "acceptance"],
}
const WORK = new Set<WorkflowStep["kind"]>(["task", "shell", "verify", "approve", "step"])
const LIVE = new Set<WorkflowRun["status"]>(["queued", "running", "waiting"])
const BUSY = new Set<WorkflowStep["state"]>(["running", "waiting"])
const BROKEN = new Set<WorkflowStep["state"]>(["failed", "cancelled", "interrupted"])

type Bucket = { key: string; name: string; steps: WorkflowStep[]; phase?: WorkflowStep }

export const live = (run: WorkflowRun) => LIVE.has(run.status)

export function stages(run: WorkflowRun, steps: readonly WorkflowStep[], tasks: readonly TaskInfo[]): Stage[] {
  const wrappers = steps.filter((s) => s.kind === "step").map((s) => `${s.id}/`)
  const unit = (s: WorkflowStep) => WORK.has(s.kind) && !wrappers.some((w) => s.id.startsWith(w))
  const buckets: Bucket[] = []
  let cur: Bucket | undefined
  for (const s of steps) {
    if (s.kind === "phase") {
      cur = { key: s.id, name: s.title.toLowerCase(), steps: [], phase: s }
      buckets.push(cur)
      continue
    }
    if (cur) {
      cur.steps.push(s)
      continue
    }
    if (unit(s)) buckets.push({ key: s.id, name: s.title.toLowerCase(), steps: [s] })
  }

  const last = buckets.length - 1
  const seen: Stage[] = buckets.map((b, idx) => {
    const units = b.steps.filter(unit)
    const ids = new Set(units.map((s) => s.id))
    const taskIDs = new Set(units.flatMap((s) => (s.taskID ? [s.taskID] : [])))
    const allIDs = new Set(b.steps.map((s) => s.id))
    const owned = tasks.filter(
      (t) =>
        taskIDs.has(t.id) ||
        (t.workflow?.runID === run.id && (ids.has(t.workflow.stepID) || allIDs.has(t.workflow.stepID))),
    )
    const done = units.filter((s) => s.state === "completed").length
    const mark: Mark = (() => {
      if (units.some((s) => BUSY.has(s.state))) return "active"
      if (idx < last) return "done"
      if (live(run)) return "active"
      if (run.status === "completed") return "done"
      if (run.status === "paused") return "pending"
      if (units.some((s) => BROKEN.has(s.state)) || run.status === "failed" || run.status === "cancelled")
        return "failed"
      return "done"
    })()
    const starts = units.map((s) => s.time.started ?? s.time.created)
    const ends = units.map((s) => s.time.completed ?? s.time.updated)
    const start = starts.length ? Math.min(...starts) : b.phase?.time.created
    const end =
      mark === "done" || mark === "failed" || (mark === "pending" && idx === last)
        ? ends.length
          ? Math.max(...ends)
          : (buckets[idx + 1]?.phase?.time.created ?? start)
        : undefined
    return {
      key: b.key,
      name: b.name,
      mark,
      paused: idx === last && run.status === "paused",
      done,
      total: units.length,
      start,
      end,
      steps: b.steps,
      units,
      tasks: owned,
    }
  })

  const plan = PLANS[run.workflow]
  if (!plan || !(live(run) || run.status === "paused")) return seen
  const names = new Set(seen.map((s) => s.name))
  const reached = seen.reduce((max, s) => Math.max(max, plan.indexOf(s.name)), -1)
  const upcoming = plan
    .slice(reached + 1)
    .filter((name) => !names.has(name))
    .map<Stage>((name) => ({
      key: `plan:${name}`,
      name,
      mark: "pending",
      paused: false,
      done: 0,
      total: 0,
      steps: [],
      units: [],
      tasks: [],
    }))
  return [...seen, ...upcoming]
}

export function title(stage: Stage): string {
  const agents = stage.units.filter((s) => s.kind === "task").length
  return agents > 1 ? `${stage.name} ×${agents}` : stage.name
}

export function status(stage: Stage, now: number): string {
  const elapsed = stage.start === undefined ? "" : clock((stage.end ?? now) - stage.start)
  const frac = stage.total > 1 ? `${stage.done}/${stage.total}` : ""
  if (stage.mark === "pending" && !stage.paused) return GLYPH.pending
  const parts = [
    stage.paused ? `${GLYPH.pending} paused` : GLYPH[stage.mark],
    stage.mark === "done" ? "" : frac,
    elapsed,
  ]
  return parts.filter(Boolean).join(" ")
}

export function focus(list: readonly Stage[]): number {
  const idx = list.findIndex((s) => s.mark === "active" || s.mark === "failed" || s.paused)
  if (idx >= 0) return idx
  const done = list.findLastIndex((s) => s.mark === "done")
  return Math.max(0, done)
}
