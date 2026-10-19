export type WorkerSource = {
  id: string
  parentID?: string
  title?: string
  outcome?: "succeeded" | "failed" | "interrupted"
  updated: number
  idle?: number
  viewed?: number
  archived?: number
}

export type WorkerLive = {
  running: ReadonlySet<string>
  approvals: ReadonlySet<string>
}

export type WorkerStatus = "running" | "approval" | "failed" | "interrupted" | "done" | "idle"

export type WorkerNode = {
  id: string
  parentID?: string
  title: string
  status: WorkerStatus
  unread: boolean
  updated: number
  idle?: number
  depth: number
  children: WorkerNode[]
}

export type WorkerRow = {
  node: WorkerNode
  expanded: boolean
  rollup: { running: number; unread: number; approval: number }
}

export type WorkerView = {
  collapsed: string[]
}

export type PaneChain = {
  hidden: WorkerNode[]
  visible: WorkerNode[]
}

export function buildWorkerTree(
  rootID: string,
  sources: readonly WorkerSource[],
  live: WorkerLive,
): WorkerNode | undefined {
  const byParent = new Map<string, WorkerSource[]>()
  for (const src of sources) {
    if (src.parentID !== undefined) byParent.set(src.parentID, [...(byParent.get(src.parentID) ?? []), src])
  }
  const root = sources.find((src) => src.id === rootID)
  if (!root) return undefined
  const seen = new Set<string>()
  const build = (src: WorkerSource, depth: number): WorkerNode => {
    seen.add(src.id)
    return {
      id: src.id,
      ...(src.parentID === undefined ? {} : { parentID: src.parentID }),
      title: src.title ?? "Untitled agent",
      status: workerStatus(src, live),
      unread: src.idle !== undefined && (src.viewed === undefined || src.idle > src.viewed),
      updated: src.updated,
      ...(src.idle === undefined ? {} : { idle: src.idle }),
      depth,
      children: (byParent.get(src.id) ?? [])
        .filter((child) => !seen.has(child.id) && child.archived === undefined)
        .toSorted((a, b) => a.updated - b.updated || a.id.localeCompare(b.id))
        .map((child) => build(child, depth + 1)),
    }
  }
  return build(root, 0)
}

function workerStatus(src: WorkerSource, live: WorkerLive): WorkerStatus {
  if (live.approvals.has(src.id)) return "approval"
  if (live.running.has(src.id)) return "running"
  if (src.outcome === "failed") return "failed"
  if (src.outcome === "interrupted") return "interrupted"
  if (src.outcome === "succeeded") return "done"
  return "idle"
}

export function findWorker(root: WorkerNode, id: string): WorkerNode | undefined {
  if (root.id === id) return root
  for (const child of root.children) {
    const hit = findWorker(child, id)
    if (hit) return hit
  }
  return undefined
}

export function workerLineage(root: WorkerNode, id: string): WorkerNode[] {
  if (root.id === id) return [root]
  for (const child of root.children) {
    const path = workerLineage(child, id)
    if (path.length > 0) return [root, ...path]
  }
  return []
}

export function workerCount(root: WorkerNode): number {
  return 1 + root.children.reduce((n, child) => n + workerCount(child), 0)
}

function descendants(node: WorkerNode): WorkerNode[] {
  return node.children.flatMap((child) => [child, ...descendants(child)])
}

export function lastActiveWorker(root: WorkerNode): WorkerNode | undefined {
  const all = descendants(root)
  const pick = (nodes: WorkerNode[]) => nodes.toSorted((a, b) => b.updated - a.updated)[0]
  return (
    pick(all.filter((node) => node.status === "approval")) ??
    pick(all.filter((node) => node.status === "running" || node.unread))
  )
}

export function flattenWorkerTree(root: WorkerNode, view: WorkerView, selectedID?: string): WorkerRow[] {
  const collapsed = new Set(view.collapsed)
  const keep = new Set(
    [
      ...(selectedID ? workerLineage(root, selectedID).slice(0, -1) : []),
      ...descendants(root)
        .filter((node) => node.status === "approval")
        .flatMap((node) => workerLineage(root, node.id).slice(0, -1)),
      ...(() => {
        const last = lastActiveWorker(root)
        return last ? workerLineage(root, last.id).slice(0, -1) : []
      })(),
    ].map((node) => node.id),
  )
  const walk = (node: WorkerNode): WorkerRow[] => {
    const expanded = node.children.length > 0 && (!collapsed.has(node.id) || keep.has(node.id))
    const sub = descendants(node)
    return [
      {
        node,
        expanded,
        rollup: {
          running: sub.filter((n) => n.status === "running").length,
          unread: sub.filter((n) => n.unread).length,
          approval: sub.filter((n) => n.status === "approval").length,
        },
      },
      ...(expanded ? node.children.flatMap(walk) : []),
    ]
  }
  return walk(root)
}

export function toggleWorker(view: WorkerView, id: string, expanded: boolean): WorkerView {
  const rest = view.collapsed.filter((val) => val !== id)
  return { collapsed: expanded ? [...rest, id] : rest }
}

export function paneChain(root: WorkerNode, selectedID: string, maxPanes: number): PaneChain {
  const lineage = workerLineage(root, selectedID)
  const cap = Math.max(1, Math.floor(maxPanes))
  const cut = Math.max(0, lineage.length - cap)
  return { hidden: lineage.slice(0, cut), visible: lineage.slice(cut) }
}

export function maxVisiblePanes(width: number, minPane: number): number {
  return Math.max(1, Math.floor(width / minPane))
}

export function restoreWorkerView(raw: string | null, root: WorkerNode): WorkerView {
  if (!raw) return { collapsed: [] }
  const parsed: unknown = (() => {
    try {
      return JSON.parse(raw)
    } catch {
      return null
    }
  })()
  const list =
    typeof parsed === "object" && parsed !== null && Array.isArray((parsed as WorkerView).collapsed)
      ? (parsed as WorkerView).collapsed
      : []
  return { collapsed: list.filter((id): id is string => typeof id === "string" && !!findWorker(root, id)) }
}

export const ROW_HEIGHT = 26
export const VIRTUAL_AT = 150
export const VIEWPORT = 320
const OVERSCAN = 8

export function windowRows(total: number, scrollTop: number): { start: number; end: number } {
  return {
    start: Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN),
    end: Math.min(total, Math.ceil((scrollTop + VIEWPORT) / ROW_HEIGHT) + OVERSCAN),
  }
}
