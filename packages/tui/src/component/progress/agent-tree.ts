import type { TaskInfo } from "@supercode/client"
import type { Mark } from "./format"

export const FADE_MS = 30_000
export const IDLE_LIMIT = 3

export type AgentInfo = { activity?: string; tokens?: number }

export type AgentRow = {
  id: string
  sessionID?: string
  /** Session that spawned this task; used to walk up the tree. */
  parentID?: string
  name: string
  activity: string
  mark: Mark
  prefix: string
  elapsed?: number
  tokens?: number
}

export type AgentTree = { rows: AgentRow[]; idle: number }

/**
 * Rows for running child sessions the task list has not reported yet, so the roster never hides
 * a child behind missing task data. With an agent we show "agent | title"; otherwise just the title.
 */
export function appendUnlistedSessions(
  rows: readonly AgentRow[],
  sessions: readonly { id: string; parentID?: string | null; agent?: string; title?: string }[],
): AgentRow[] {
  const known = new Set(rows.flatMap((row) => (row.sessionID ? [row.sessionID] : [])))
  const extra = sessions.filter((session) => !known.has(session.id))
  if (extra.length === 0) return [...rows]
  return [
    ...rows,
    ...extra.map((session) => ({
      id: `session:${session.id}`,
      sessionID: session.id,
      parentID: session.parentID ?? undefined,
      name: session.agent ?? session.title ?? "agent",
      activity: session.agent ? (session.title ?? "") : "",
      mark: "active" as const,
      prefix: "",
    })),
  ]
}

/** A tree row resolved for display: cursor position and whether it is the session on screen. */
export type AgentTreeRow = AgentRow & {
  /** Synthetic row carrying the session the family belongs to. */
  root: boolean
  /** The transcript on screen is this row's session. */
  here: boolean
  /** The roster cursor is on this row. */
  cursor: boolean
}

/**
 * Display rows for the roster: an optional root row first, then the tree, with cursor and
 * "you are here" resolved from the session on screen. Pure so the markers stay testable.
 */
export function treeRows(
  tree: AgentTree,
  input: { sessionID: string; selected?: number; root?: { name: string; sessionID?: string } },
): AgentTreeRow[] {
  const root: AgentTreeRow[] = input.root
    ? [
        {
          id: `root:${input.root.sessionID ?? "session"}`,
          sessionID: input.root.sessionID,
          name: input.root.name,
          activity: input.root.sessionID === input.sessionID ? "you are here" : "parent session",
          mark: "pending",
          prefix: "",
          here: input.root.sessionID === input.sessionID,
          cursor: input.selected === 0,
          root: true,
        },
      ]
    : []
  return [
    ...root,
    ...tree.rows.map((row, index) => ({
      ...row,
      root: false,
      here: row.sessionID !== undefined && row.sessionID === input.sessionID,
      cursor: input.selected === index + root.length,
    })),
  ]
}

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
        parentID: t.parentID,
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
