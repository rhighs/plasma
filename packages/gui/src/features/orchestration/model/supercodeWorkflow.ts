import type { WorkflowDetail, WorkflowRun1, WorkflowStep1 } from "@supercode/client"
import type {
  SupercodeTransport,
  SupercodeWorkflowAction,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type RunStatus = WorkflowRun1["status"]
export type StepState = WorkflowStep1["state"]

const CONTROLS: Record<RunStatus, readonly SupercodeWorkflowAction[]> = {
  queued: ["pause", "cancel"],
  running: ["pause", "cancel"],
  waiting: ["pause", "cancel"],
  paused: ["resume", "cancel"],
  failed: ["retry"],
  completed: [],
  cancelled: [],
}

export const runControls = (status: RunStatus): readonly SupercodeWorkflowAction[] => CONTROLS[status]

export const runActive = (status: RunStatus): boolean =>
  status !== "completed" && status !== "failed" && status !== "cancelled"

export const canSaveRun = (run: WorkflowRun1): boolean => run.source === "dynamic" && run.status === "completed"

export type StepNode = {
  step: WorkflowStep1
  depth: number
  needsApproval: boolean
  retried: boolean
}

export const stepTree = (steps: readonly WorkflowStep1[]): StepNode[] => {
  const ids = new Set(steps.map((s) => s.id))
  const kids = new Map<string | undefined, WorkflowStep1[]>()
  steps.forEach((s) => {
    const key = s.parentID && ids.has(s.parentID) ? s.parentID : undefined
    kids.set(key, [...(kids.get(key) ?? []), s])
  })
  const walk = (parent: string | undefined, depth: number): StepNode[] =>
    (kids.get(parent) ?? [])
      .toSorted((a, b) => a.time.created - b.time.created || a.id.localeCompare(b.id))
      .flatMap((step) => [
        { step, depth, needsApproval: step.kind === "approve" && step.state === "waiting", retried: step.attempt > 1 },
        ...walk(step.id, depth + 1),
      ])
  return walk(undefined, 0)
}

export type RunSummary = {
  total: number
  completed: number
  failed: number
  running: number
  waiting: number
  partial: boolean
}

export const runSummary = (run: WorkflowRun1, steps: readonly WorkflowStep1[]): RunSummary => {
  const count = (state: StepState) => steps.filter((s) => s.state === state).length
  const completed = count("completed")
  const failed = count("failed") + count("interrupted")
  return {
    total: steps.length,
    completed,
    failed,
    running: count("running"),
    waiting: count("waiting"),
    partial: (run.status === "failed" || run.status === "cancelled") && completed > 0,
  }
}

export const runWaitingReason = (run: WorkflowRun1, steps: readonly WorkflowStep1[]): string | undefined => {
  if (run.status !== "waiting" && run.status !== "paused") return undefined
  const approval = steps.find((s) => s.kind === "approve" && s.state === "waiting")
  if (approval) return `Waiting for approval: ${approval.title}`
  return run.reason ?? (run.status === "paused" ? "Paused" : "Waiting")
}

export const stepEvidence = (step: WorkflowStep1): { label: string; value: string }[] =>
  [
    { label: "Input", value: show(step.input) },
    { label: "Result", value: show(step.result) },
    { label: "Error", value: step.error ?? "" },
  ].filter((e) => e.value !== "")

const show = (val: unknown): string => {
  if (val === null || val === undefined) return ""
  return typeof val === "string" ? val : JSON.stringify(val, null, 2)
}

export const stepIdentity = (step: WorkflowStep1) => ({
  run: step.runID,
  step: step.id,
  task: step.taskID,
  attempt: step.attempt,
})

export type WorkflowOutcome = { kind: "ok"; run: WorkflowRun1 } | { kind: "rejected"; message: string }

const errMessage = (err: unknown): string =>
  err instanceof Error && err.message ? err.message : "Workflow request failed"

export const controlRun = async (
  transport: Pick<SupercodeTransport, "controlWorkflow">,
  run: WorkflowRun1,
  action: SupercodeWorkflowAction,
): Promise<WorkflowOutcome> => {
  if (!runControls(run.status).includes(action))
    return { kind: "rejected", message: `Cannot ${action} a ${run.status} run` }
  return transport.controlWorkflow(run.id, action).then(
    (next): WorkflowOutcome => ({ kind: "ok", run: next }),
    (err: unknown): WorkflowOutcome => ({ kind: "rejected", message: errMessage(err) }),
  )
}

export type WorkflowSnapshot = { runs: WorkflowRun1[]; detail?: WorkflowDetail }

export const loadSnapshot = async (
  transport: Pick<SupercodeTransport, "workflowRuns" | "workflowDetail">,
  sessionID: string,
  selected?: string,
): Promise<WorkflowSnapshot> => {
  const runs = (await transport.workflowRuns(sessionID)).toSorted((a, b) => b.time.created - a.time.created)
  const pick = runs.find((r) => r.id === selected) ?? runs[0]
  if (!pick) return { runs }
  const detail = await transport.workflowDetail(pick.id)
  return { runs, detail }
}
