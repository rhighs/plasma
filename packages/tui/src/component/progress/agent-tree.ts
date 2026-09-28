import type { TaskInfo } from "@supercode/client"
import type { Mark } from "./format"

export const FADE_MS = 30_000
export const IDLE_LIMIT = 3

export type AgentInfo = { activity?: string; tokens?: number }

export type AgentRow = {
  id: string
  sessionID?: string
  name: string
  activity: string
  mark: Mark
  prefix: string
  elapsed?: number
  tokens?: number
}

export type AgentTree = { rows: AgentRow[]; idle: number }

const FINISHED = new Set<TaskInfo["status"]>(["completed", "failed", "cancelled", "timed_out"])

export function mark(status: TaskInfo["status"]): Mark {
  if (status === "running") return "active"
  if (status === "completed") return "done"
  if (status === "failed" || status === "timed_out" || status === "cancelled") return "failed"
  return "pending"
}

export function agentTree(
  tasks: readonly TaskInfo[],
  now: number,
  info: (task: TaskInfo) => AgentInfo = () => ({}),
): AgentTree {
  const shown = tasks.filter(
    (t) => !FINISHED.has(t.status) || now - (t.time.completed ?? t.time.updated) < FADE_MS,
  )
  const idle = shown.filter((t) => mark(t.status) === "pending")
  const collapse = idle.length > IDLE_LIMIT
  const keep = collapse ? shown.filter((t) => mark(t.status) !== "pending") : shown
  const sessions = new Set(keep.flatMap((t) => (t.sessionID ? [t.sessionID] : [])))
  const kids = (parent: string | undefined) =>
    keep.filter((t) => (parent === undefined ? !sessions.has(t.parentID) : t.parentID === parent))
  const rows: AgentRow[] = []
  const walk = (list: readonly TaskInfo[], lead: string, depth: number) =>
    list.forEach((t, idx) => {
      const tail = idx === list.length - 1
      const extra = info(t)
      const end = FINISHED.has(t.status) ? (t.time.completed ?? t.time.updated) : now
      rows.push({
        id: t.id,
        sessionID: t.sessionID,
        name: t.owner ?? t.agent ?? "agent",
        activity: (t.status === "running" ? extra.activity : undefined) ?? t.title,
        mark: mark(t.status),
        prefix: depth === 0 ? "" : `${lead}${tail ? "└ " : "├ "}`,
        elapsed: t.time.started === undefined ? undefined : end - t.time.started,
        tokens: extra.tokens || undefined,
      })
      if (t.sessionID) walk(kids(t.sessionID), depth === 0 ? "" : `${lead}${tail ? "  " : "│ "}`, depth + 1)
    })
  walk(kids(undefined), "", 0)
  return { rows, idle: collapse ? idle.length : 0 }
}
