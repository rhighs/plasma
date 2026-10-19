import { isConflictError } from "@supercode/client"
import type { WorkflowDesign, WorkflowDesignTask, WorkflowStep1 } from "@supercode/client"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type NodeState = WorkflowStep1["state"] | "planned"

export type GraphNode = {
  task: WorkflowDesignTask
  role: string
  level: number
  state: NodeState
  attempts: WorkflowStep1[]
  blockedBy: string[]
}

export type DesignGraph = { nodes: GraphNode[]; levels: GraphNode[][]; edges: { from: string; to: string }[] }

const belongs = (taskID: string, stepID: string): boolean =>
  stepID === taskID || stepID.startsWith(`${taskID}:repair`) || stepID.startsWith(`${taskID}:retry`)

export const taskAttempts = (taskID: string, steps: readonly WorkflowStep1[]): WorkflowStep1[] =>
  steps.filter((s) => belongs(taskID, s.id)).toSorted((a, b) => a.time.created - b.time.created)

const nodeState = (attempts: readonly WorkflowStep1[], stale: boolean): NodeState => {
  const last = attempts.at(-1)
  if (!last) return "planned"
  return stale && (last.state === "running" || last.state === "waiting") ? "interrupted" : last.state
}

export const designGraph = (
  design: WorkflowDesign,
  steps: readonly WorkflowStep1[] = [],
  stale = false,
): DesignGraph => {
  const depth = new Map<string, number>()
  const level = (t: WorkflowDesignTask, trail: readonly string[] = []): number => {
    const known = depth.get(t.id)
    if (known !== undefined) return known
    if (trail.includes(t.id)) return 0
    const val = t.dependsOn.reduce((max, id) => {
      const dep = design.tasks.find((x) => x.id === id)
      return dep ? Math.max(max, level(dep, [...trail, t.id]) + 1) : max
    }, 0)
    depth.set(t.id, val)
    return val
  }
  const roles = new Map(design.roles.map((r) => [r.id, r.name]))
  const nodes = design.tasks.map((task): GraphNode => {
    const attempts = taskAttempts(task.id, steps)
    return {
      task,
      role: roles.get(task.role) ?? task.role,
      level: level(task),
      state: nodeState(attempts, stale),
      attempts,
      blockedBy: [],
    }
  })
  const byID = new Map(nodes.map((n) => [n.task.id, n]))
  nodes.forEach((n) => {
    n.blockedBy = n.state === "planned" ? n.task.dependsOn.filter((d) => byID.get(d)?.state !== "completed") : []
  })
  const top = nodes.reduce((max, n) => Math.max(max, n.level), -1)
  return {
    nodes,
    levels: Array.from({ length: top + 1 }, (_, i) => nodes.filter((n) => n.level === i)),
    edges: design.tasks.flatMap((t) => t.dependsOn.map((from) => ({ from, to: t.id }))),
  }
}

export const nodeWhy = (node: GraphNode): string | undefined => {
  if (node.state === "waiting") return node.task.gate?.kind === "approval" ? "Waiting for your approval" : "Waiting"
  if (node.state === "planned" && node.blockedBy.length > 0) return `Waiting for ${node.blockedBy.join(", ")}`
  if (node.state === "failed") return node.attempts.at(-1)?.error ?? "Failed"
  return undefined
}

export const emptyDesign = (name: string): WorkflowDesign => ({
  name,
  revision: 0,
  roles: [{ id: "dev", name: "Developer" }],
  tasks: [],
})

export const patchTask = (design: WorkflowDesign, id: string, patch: Partial<WorkflowDesignTask>): WorkflowDesign => ({
  ...design,
  tasks: design.tasks.map((t) => (t.id === id ? { ...t, ...patch } : t)),
})

export const addTask = (design: WorkflowDesign): WorkflowDesign => {
  const id = Array.from({ length: design.tasks.length + 1 }, (_, i) => `task${i + 1}`).find(
    (c) => !design.tasks.some((t) => t.id === c),
  )!
  return {
    ...design,
    tasks: [
      ...design.tasks,
      { id, title: `Task ${design.tasks.length + 1}`, prompt: "", role: design.roles[0]?.id ?? "", dependsOn: [] },
    ],
  }
}

export const removeTask = (design: WorkflowDesign, id: string): WorkflowDesign => ({
  ...design,
  tasks: design.tasks
    .filter((t) => t.id !== id)
    .map((t) => ({
      ...t,
      dependsOn: t.dependsOn.filter((d) => d !== id),
      ...(t.gate?.repair?.task === id
        ? { gate: { kind: t.gate.kind, ...(t.gate.commands ? { commands: t.gate.commands } : {}) } }
        : {}),
    })),
})

export const setTaskGate = (
  design: WorkflowDesign,
  id: string,
  kind: "review" | "test" | "approval" | "",
): WorkflowDesign => ({
  ...design,
  tasks: design.tasks.map((t) => {
    if (t.id !== id) return t
    const { gate: _gate, ...rest } = t
    return kind === "" ? rest : { ...rest, gate: { kind } }
  }),
})

export type DesignOutcome =
  | { kind: "ok"; design: WorkflowDesign }
  | { kind: "rejected"; message: string }
  | { kind: "conflict"; message: string }

const failure = (err: unknown): DesignOutcome => {
  const message =
    err instanceof Error && err.message
      ? err.message
      : typeof err === "object" && err !== null && "message" in err
        ? String(err.message)
        : "Workflow request failed"
  return isConflictError(err) ? { kind: "conflict", message } : { kind: "rejected", message }
}

export const reviseDesign = (
  transport: Pick<SupercodeTransport, "reviseWorkflowDesign">,
  input: { sessionID: string; instruction: string; design?: WorkflowDesign },
): Promise<DesignOutcome> =>
  input.instruction.trim()
    ? transport
        .reviseWorkflowDesign({ ...input, instruction: input.instruction.trim() })
        .then((design): DesignOutcome => ({ kind: "ok", design }), failure)
    : Promise.resolve({ kind: "rejected", message: "Describe the change you want" })

export const saveDesign = (
  transport: Pick<SupercodeTransport, "saveWorkflowDesign">,
  input: { sessionID: string; design: WorkflowDesign; scope?: "project" | "global" },
): Promise<DesignOutcome> =>
  transport
    .saveWorkflowDesign({ ...input, expectedRevision: input.design.revision })
    .then((design): DesignOutcome => ({ kind: "ok", design }), failure)

export const designDirty = (saved: WorkflowDesign | undefined, draft: WorkflowDesign): boolean =>
  !saved || JSON.stringify({ ...saved, source: undefined }) !== JSON.stringify({ ...draft, source: undefined })
