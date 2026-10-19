import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import type { ConnectionStatus } from "@supercode/plugin/tui/context"
import type { ResolvedTheme } from "@supercode/theme/tui"
import type { RGBA } from "@opentui/core"
import { clock, SEP } from "../../component/progress/format"
import { resultText } from "./evidence"

/**
 * The read model behind the workflow panel. Every field comes from runtime state
 * or is explicitly derived from it (elapsed time, staleness age). Nothing here
 * invents progress: unknown inputs degrade to `unknown`, never to success.
 */

/** The runtime's own state vocabulary, plus `unknown` for a row the runtime has no state for. */
export type RowState =
  | "pending"
  | "ready"
  | "blocked"
  | "running"
  | "waiting"
  | "completed"
  | "failed"
  | "cancelled"
  | "timed_out"
  | "interrupted"
  | "unknown"

export type PanelRow = {
  readonly id: string
  readonly depth: number
  readonly kind: WorkflowStep["kind"]
  readonly title: string
  readonly state: RowState
  readonly task?: TaskInfo
  /** Row has children that can be collapsed. */
  readonly group: boolean
  /** Completed/total immediate children, for group rows. */
  readonly groupDone?: number
  readonly groupTotal?: number
  readonly attempt: number
  readonly owner?: string
  readonly sessionID?: string
  readonly started?: number
  readonly ended?: number
  /** Last runtime write for the step or its task; the freshness source. */
  readonly updated: number
  /** Unfinished dependencies of a blocked task, by title (ids when the task is not loaded). */
  readonly blockedBy: readonly string[]
  /** Evidence text for the row: step error or result. */
  readonly evidence?: string
  /** A failure reason, kept separate so the view can tone it. */
  readonly error?: string
}

// Partial so a runtime state this client does not map degrades to `unknown`, never to success.
const STEP_STATE: Partial<Record<WorkflowStep["state"], RowState>> = {
  pending: "pending",
  running: "running",
  waiting: "waiting",
  completed: "completed",
  failed: "failed",
  cancelled: "cancelled",
  interrupted: "interrupted",
}

const TASK_STATE: Partial<Record<TaskInfo["status"], RowState>> = {
  pending: "pending",
  blocked: "blocked",
  ready: "ready",
  running: "running",
  waiting: "waiting",
  completed: "completed",
  failed: "failed",
  cancelled: "cancelled",
  timed_out: "timed_out",
}

const TERMINAL_TASK = new Set<TaskInfo["status"]>(["completed", "failed", "cancelled", "timed_out"])

/** `log` steps are raw records with no work state; showing them would bury the tree in prose. */
const HIDDEN = new Set<WorkflowStep["kind"]>(["log"])

const LABEL: Record<RowState, string> = {
  pending: "pending",
  ready: "ready",
  blocked: "blocked",
  running: "running",
  waiting: "waiting",
  completed: "done",
  failed: "failed",
  cancelled: "cancelled",
  timed_out: "timed out",
  interrupted: "interrupted",
  unknown: "unknown",
}

export const stateLabel = (state: RowState): string => LABEL[state]

/** State glyphs; colour never carries the state alone, every row also names it. */
export const STATE_GLYPH: Record<RowState, string> = {
  pending: "○",
  ready: "○",
  blocked: "⊘",
  running: "◐",
  waiting: "◌",
  completed: "✓",
  failed: "×",
  cancelled: "×",
  timed_out: "×",
  interrupted: "○",
  unknown: "?",
}

export function stateTone(theme: ResolvedTheme, state: RowState): RGBA {
  const text = theme.text
  if (state === "running") return text.activity
  if (state === "failed" || state === "timed_out") return text.feedback.error.base
  if (state === "blocked" || state === "waiting") return text.feedback.warning.base
  if (state === "completed") return text.base
  return text.muted
}

const RUN_STATE: Record<WorkflowRun["status"], RowState> = {
  queued: "pending",
  running: "running",
  waiting: "waiting",
  paused: "interrupted",
  failed: "failed",
  completed: "completed",
  cancelled: "cancelled",
}

export const runState = (status: WorkflowRun["status"]): RowState => RUN_STATE[status]

/** Initial-cursor candidates: the first row in one of these states is focused for the user. */
const FOCUS = new Set<RowState>(["running", "waiting", "ready", "blocked", "failed", "timed_out"])

/** The row a fresh cursor starts on: the first one needing attention, else the top. */
export function focusIndex(rows: readonly PanelRow[]): number {
  const index = rows.findIndex((row) => row.kind !== "phase" && FOCUS.has(row.state))
  if (index >= 0) return index
  return Math.max(
    0,
    rows.findIndex((row) => FOCUS.has(row.state)),
  )
}

/**
 * A running row whose last write is older than this is annotated "no update";
 * a display heuristic, not a failure signal. Threshold needs measurement per
 * DOC-129; do not derive failure or completion percentage from it.
 */
export const QUIET_AFTER = 120_000

/** Flatten runtime steps and tasks into the panel's tree order. */
export function panelRows(
  steps: readonly WorkflowStep[],
  tasks: readonly TaskInfo[],
  collapsed: ReadonlySet<string>,
): PanelRow[] {
  const byTaskID = new Map(tasks.map((task) => [task.id, task]))
  // Step ids repeat across runs of the same workflow and tasks outlive their run in the root session,
  // so the step→task fallback is scoped to the displayed run; a prior run's task must never attach.
  const runID = steps[0]?.runID
  const byStepID = new Map(
    tasks.flatMap((task) =>
      task.workflow && task.workflow.runID === runID ? ([[task.workflow.stepID, task]] as const) : [],
    ),
  )
  type Node = { step: WorkflowStep; task?: TaskInfo; children: Node[] }
  const nodes = new Map<string, Node>()
  const roots: Node[] = []
  // Units before the first phase sit at the root; each phase collects the units after it.
  let container = roots
  for (const step of steps) {
    if (HIDDEN.has(step.kind)) continue
    const task = step.taskID ? byTaskID.get(step.taskID) : byStepID.get(step.id)
    const node: Node = { step, ...(task ? { task } : {}), children: [] }
    if (step.kind === "phase") {
      roots.push(node)
      container = node.children
      continue
    }
    nodes.set(step.id, node)
    // A visible parent id receives the child; ids the runtime uses purely as prefixes
    // (parallel/pipeline branch scopes) have no row and the child stays in its phase.
    const parent = step.parentID ? nodes.get(step.parentID) : undefined
    if (parent) parent.children.push(node)
    else container.push(node)
  }

  const rows: PanelRow[] = []
  const visit = (node: Node, depth: number) => {
    const groupTotal = node.children.length
    const groupDone = node.children.filter((child) => stateOf(child.step, child.task) === "completed").length
    rows.push(toRow(node.step, node.task, byTaskID, depth, groupTotal, groupDone))
    if (collapsed.has(node.step.id)) return
    for (const child of node.children) visit(child, depth + 1)
  }
  for (const root of roots) visit(root, 0)
  return rows
}

function toRow(
  step: WorkflowStep,
  task: TaskInfo | undefined,
  tasks: ReadonlyMap<string, TaskInfo>,
  depth: number,
  groupTotal: number,
  groupDone: number,
): PanelRow {
  const updated = Math.max(step.time.updated, task?.time.updated ?? 0)
  const state = stateOf(step, task)
  const evidence = resultText({ step, ...(task ? { task } : {}) })
  return {
    id: step.id,
    depth,
    kind: step.kind,
    title: step.title,
    state,
    ...(task ? { task } : {}),
    group: groupTotal > 0,
    ...(groupTotal > 0 ? { groupTotal, groupDone } : {}),
    attempt: step.attempt,
    ...((task?.owner ?? task?.agent) ? { owner: task?.owner ?? task?.agent } : {}),
    ...(task?.sessionID ? { sessionID: task.sessionID } : {}),
    ...((step.time.started ?? task?.time.started) ? { started: step.time.started ?? task?.time.started } : {}),
    ...((step.time.completed ?? task?.time.completed) ? { ended: step.time.completed ?? task?.time.completed } : {}),
    updated,
    blockedBy: task?.status === "blocked" ? blockedBy(task, tasks) : [],
    ...((step.error ?? task?.error) ? { error: step.error ?? task?.error } : {}),
    ...(evidence ? { evidence } : {}),
  }
}

function stateOf(step: WorkflowStep, task: TaskInfo | undefined): RowState {
  const fromStep = STEP_STATE[step.state] ?? "unknown"
  if (!task) return fromStep
  // Both writes are authoritative for their entity; the newest write reflects the
  // task's finer-grained state while the step waits on it, and the step's final
  // verdict (a schema-mismatch failure) once the task settled.
  return task.time.updated >= step.time.updated ? (TASK_STATE[task.status] ?? "unknown") : fromStep
}

function blockedBy(task: TaskInfo, tasks: ReadonlyMap<string, TaskInfo>): string[] {
  return task.dependencies.flatMap((id) => {
    const dependency = tasks.get(id)
    if (dependency && TERMINAL_TASK.has(dependency.status)) return []
    return [dependency?.title ?? id]
  })
}

/** Elapsed time in ms: started→ended, or started→now while unsettled. */
export function elapsed(row: Pick<PanelRow, "started" | "ended">, now: number): number | undefined {
  if (row.started === undefined) return undefined
  return (row.ended ?? now) - row.started
}

/** A row believed running whose expected write is missing; annotate, never fail. */
export function quiet(row: Pick<PanelRow, "state" | "updated">, now: number): boolean {
  return row.state === "running" && now - row.updated > QUIET_AFTER
}

/** The newest runtime write the panel can see for this run. */
export function latestWrite(run: WorkflowRun, steps: readonly WorkflowStep[], tasks: readonly TaskInfo[]): number {
  return Math.max(
    run.time.updated,
    ...steps.map((step) => step.time.updated),
    ...tasks.filter((task) => task.workflow?.runID === run.id).map((task) => task.time.updated),
    0,
  )
}

/** One line of state + age for a row. `no update` is a heuristic label, not a verdict. */
export function rowMeta(row: PanelRow, now: number): string {
  const used = elapsed(row, now)
  const age = now - row.updated
  return [
    stateLabel(row.state),
    row.attempt > 1 ? `attempt ${row.attempt}` : "",
    row.owner ?? "",
    used === undefined ? "" : clock(used),
    quiet(row, now) ? `no update ${clock(age)}` : "",
  ]
    .filter(Boolean)
    .join(SEP)
}

export function panelCounts(rows: readonly PanelRow[]) {
  const units = rows.filter((row) => row.kind !== "phase")
  return {
    total: units.length,
    done: units.filter((row) => row.state === "completed").length,
    running: units.filter((row) => row.state === "running").length,
    waiting: units.filter((row) => row.state === "waiting" || row.state === "ready").length,
    blocked: units.filter((row) => row.state === "blocked").length,
    failed: units.filter((row) => row.state === "failed" || row.state === "timed_out").length,
  }
}

export function phaseWord(rows: readonly PanelRow[], idx: number): string {
  const end = rows.findIndex((row, i) => i > idx && row.kind === "phase")
  const units = rows.slice(idx + 1, end < 0 ? undefined : end)
  if (units.length === 0) return "pending"
  if (units.some((row) => row.state === "failed" || row.state === "timed_out")) return "failed"
  if (units.every((row) => row.state === "completed")) return "done"
  if (units.some((row) => row.state === "running")) return "running"
  if (units.some((row) => row.state === "waiting" || row.state === "blocked")) return "waiting"
  if (units.some((row) => row.state === "completed")) return "running"
  return "pending"
}

export function agentCounts(rows: readonly PanelRow[]) {
  const agents = rows.filter((row) => row.kind !== "phase" && row.task !== undefined)
  return {
    total: agents.length,
    done: agents.filter((row) => row.state === "completed").length,
    running: agents.filter((row) => row.state === "running").length,
  }
}

/**
 * Freshness of the projected state. A missed connection is reported as such; it is
 * never evidence that running work failed, only that this client cannot currently verify it.
 */
export function freshnessLabel(status: ConnectionStatus, latest: number | undefined, now: number): string {
  const age = latest === undefined ? undefined : Math.max(0, now - latest)
  if (status !== "connected")
    return age === undefined ? `${status} · state unverified` : `${status} · last state ${clock(age)} ago`
  return age === undefined ? "no state observed" : `updated ${clock(age)} ago`
}
