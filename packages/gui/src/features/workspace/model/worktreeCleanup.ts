import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type WorktreeTransport = Pick<
  SupercodeTransport,
  "projects" | "worktrees" | "changes" | "sessionCount" | "removeWorktree"
>

export type WorktreeReason = "dirty" | "unknown" | "sessions"

export type WorktreeRow = {
  directory: string
  changes: string[] | null
  sessions: number | null
  reasons: WorktreeReason[]
}

export type CleanupResult = { kind: "removed" } | { kind: "confirm"; row: WorktreeRow }

export function confirmPhrase(directory: string) {
  return directory.split(/[\\/]/).filter(Boolean).at(-1) ?? directory
}

export async function inspectWorktrees(t: WorktreeTransport, directory: string) {
  const project = (await t.projects()).find((p) => p.canonical === directory || p.sandboxes.includes(directory))
  if (!project) return { projectID: undefined, rows: [] as WorktreeRow[] }
  const dirs = (await t.worktrees(project.id)).filter((d) => d !== project.canonical)
  return { projectID: project.id, rows: await Promise.all(dirs.map((d) => inspectOne(t, d))) }
}

export async function inspectOne(t: WorktreeTransport, directory: string): Promise<WorktreeRow> {
  const [changes, sessions] = await Promise.all([
    t.changes(directory).catch(() => null),
    t.sessionCount(directory).catch(() => null),
  ])
  const reasons: WorktreeReason[] = [
    ...(changes === null || sessions === null ? (["unknown"] as const) : []),
    ...(changes?.length ? (["dirty"] as const) : []),
    ...(sessions ? (["sessions"] as const) : []),
  ]
  return { directory, changes, sessions, reasons }
}

export async function cleanupWorktree(
  t: WorktreeTransport,
  projectID: string,
  directory: string,
  confirmed: readonly WorktreeReason[] = [],
  typed = "",
): Promise<CleanupResult> {
  const row = await inspectOne(t, directory)
  if (confirmed.length > 0 && typed !== confirmPhrase(directory)) return { kind: "confirm", row }
  if (row.reasons.some((r) => !confirmed.includes(r))) return { kind: "confirm", row }
  const res = await t.removeWorktree({ projectID, directory, force: row.reasons.length > 0 || confirmed.length > 0 })
  if (res === "removed") return { kind: "removed" }
  const reasons: WorktreeReason[] = row.reasons.includes("dirty") ? row.reasons : [...row.reasons, "dirty"]
  return { kind: "confirm", row: { ...row, reasons } }
}
