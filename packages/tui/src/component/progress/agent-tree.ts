import type { TaskInfo } from "@supercode/client"
import type { Mark } from "./format"

export const FADE_MS = 30_000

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

export type AgentTree = { rows: AgentRow[] }

/**
 * Rows for running child sessions the task list has not reported yet, so the roster never hides
 * a child behind missing task data. With an agent we show "agent | title"; otherwise just the title.
 */
export function appendUnlistedSessions(
  rows: readonly AgentRow[],
  sessions: readonly { id: string; parentID?: string | null; agent?: string; title?: string }[],
  options: { nested?: boolean } = {},
): AgentRow[] {
  const known = new Set(rows.flatMap((row) => (row.sessionID ? [row.sessionID] : [])))
  const extra = sessions.filter((session) => !known.has(session.id))
  if (extra.length === 0) return [...rows]
  const base = [...rows]
  if (options.nested) {
    // The appended rows are top-level siblings, so the previous last top-level row keeps its branch
    // and its subtree keeps the vertical line that branch draws.
    const last = base.findLastIndex((row) => row.prefix === "└── ")
    if (last >= 0) {
      base[last] = { ...base[last]!, prefix: "├── " }
      for (let index = last + 1; index < base.length; index++) {
        const row = base[index]!
        if (!row.prefix.startsWith("    ")) break
        base[index] = { ...row, prefix: `│   ${row.prefix.slice(4)}` }
      }
    }
  }
  return [
    ...base,
    ...extra.map((session, index) => ({
      id: `session:${session.id}`,
      sessionID: session.id,
      parentID: session.parentID ?? undefined,
      name: session.agent ?? session.title ?? "agent",
      activity: session.agent ? (session.title ?? "") : "",
      mark: "active" as const,
      prefix: options.nested ? (index === extra.length - 1 ? "└── " : "├── ") : "",
    })),
  ]
}

/** A tree row resolved for display: cursor position and whether it is the session on screen. */
export type AgentTreeRow = AgentRow & {
  /** The transcript on screen is this row's session. */
  here: boolean
  /** The roster cursor is on this row. */
  cursor: boolean
}

/** Display rows for the roster with the cursor and the session on screen resolved. */
export function treeRows(tree: AgentTree, input: { sessionID: string; selected?: number }): AgentTreeRow[] {
  return tree.rows.map((row, index) => ({
    ...row,
    here: row.sessionID !== undefined && row.sessionID === input.sessionID,
    cursor: input.selected === index,
  }))
}

const FINISHED = new Set<TaskInfo["status"]>(["completed", "failed", "cancelled", "timed_out"])

export function mark(status: TaskInfo["status"]): Mark {
  // Waiting is running but held on a person, so it stays visibly alive in the roster.
  if (status === "running" || status === "waiting") return "active"
  if (status === "completed") return "done"
  if (status === "failed" || status === "timed_out" || status === "cancelled") return "failed"
  return "pending"
}

export function agentTree(
  tasks: readonly TaskInfo[],
  now: number,
  info: (task: TaskInfo) => AgentInfo = () => ({}),
  options: { nested?: boolean } = {},
): AgentTree {
  // Only live work and recently finished agents: queued tasks must not leave a dead roster behind.
  const shown = tasks.filter((t) =>
    FINISHED.has(t.status)
      ? now - (t.time.completed ?? t.time.updated) < FADE_MS
      : t.status === "running" || t.status === "waiting",
  )
  const sessions = new Set(shown.flatMap((t) => (t.sessionID ? [t.sessionID] : [])))
  const kids = (parent: string | undefined) =>
    shown.filter((t) => (parent === undefined ? !sessions.has(t.parentID) : t.parentID === parent))
  const rows: AgentRow[] = []
  const walk = (list: readonly TaskInfo[], lead: string, depth: number) =>
    list.forEach((t, idx) => {
      const tail = idx === list.length - 1
      const extra = info(t)
      const end = FINISHED.has(t.status) ? (t.time.completed ?? t.time.updated) : now
      // Nested rows are children of a session shown as the tree root, so the top level branches too.
      const branch = options.nested === true || depth > 0
      rows.push({
        id: t.id,
        sessionID: t.sessionID,
        parentID: t.parentID,
        name: t.owner ?? t.agent ?? "agent",
        activity: (t.status === "running" ? extra.activity : undefined) ?? t.title,
        mark: mark(t.status),
        prefix: branch ? `${lead}${tail ? "└── " : "├── "}` : "",
        elapsed: t.time.started === undefined ? undefined : end - t.time.started,
        tokens: extra.tokens || undefined,
      })
      if (t.sessionID) walk(kids(t.sessionID), branch ? `${lead}${tail ? "    " : "│   "}` : "", depth + 1)
    })
  walk(kids(undefined), "", 0)
  return { rows }
}
