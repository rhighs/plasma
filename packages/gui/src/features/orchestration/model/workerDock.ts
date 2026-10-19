import { maxVisiblePanes, workerLineage, type WorkerNode } from "./workerTree"

export const DOCK_VISIBLE_CAP = 3
export const DOCK_MIN_PANE = 360
export const DOCK_DEFAULT_WIDTH = 420
export const DOCK_MIN_WIDTH = 240
export const DOCK_MAX_WIDTH = 960

export type DockState = {
  panes: string[]
  pinned: string[]
  selected?: string
  widths: Record<string, number>
}

export type DockWindow = {
  visible: string[]
  overflow: string[]
}

export type DockLayout = {
  cap: number
  overlay: boolean
}

export const emptyDock: DockState = { panes: [], pinned: [], widths: {} }

export function openWorker(state: DockState, tree: WorkerNode, id: string): DockState {
  if (state.panes.includes(id)) return { ...state, selected: id }
  const lineage = workerLineage(tree, id)
    .slice(1)
    .map((node) => node.id)
  if (lineage.length === 0) return state
  const depth = (pane: string) => workerLineage(tree, pane).length || Number.POSITIVE_INFINITY
  const kept = state.panes.filter((pane) => state.pinned.includes(pane) && !lineage.includes(pane))
  const panes = [...kept, ...lineage].toSorted(
    (a, b) => depth(a) - depth(b) || Number(lineage.includes(a)) - Number(lineage.includes(b)),
  )
  return { ...state, panes, selected: id }
}

export function focusWorker(state: DockState, id: string | undefined): DockState {
  if (id !== undefined && !state.panes.includes(id)) return state
  return { ...state, selected: id }
}

export function closePane(state: DockState, id: string): DockState {
  if (!state.panes.includes(id)) return state
  const panes = state.panes.filter((pane) => pane !== id)
  const selected = state.selected === id ? panes.at(-1) : state.selected
  return {
    panes,
    pinned: state.pinned.filter((pane) => pane !== id),
    widths: Object.fromEntries(Object.entries(state.widths).filter(([key]) => key !== id)),
    ...(selected === undefined ? {} : { selected }),
  }
}

export function togglePin(state: DockState, id: string): DockState {
  if (!state.panes.includes(id)) return state
  return {
    ...state,
    pinned: state.pinned.includes(id) ? state.pinned.filter((pane) => pane !== id) : [...state.pinned, id],
  }
}

export function resizePane(state: DockState, id: string, width: number): DockState {
  if (!state.panes.includes(id)) return state
  const next = Math.min(DOCK_MAX_WIDTH, Math.max(DOCK_MIN_WIDTH, Math.round(width)))
  return { ...state, widths: { ...state.widths, [id]: next } }
}

export function dockWindow(state: DockState, cap: number): DockWindow {
  const size = Math.max(1, Math.floor(cap))
  const len = state.panes.length
  const idx = state.selected === undefined ? len - 1 : state.panes.indexOf(state.selected)
  const lead = size > 1 ? 1 : 0
  const start = Math.max(0, Math.min(idx - lead, len - size))
  return {
    visible: state.panes.slice(start, start + size),
    overflow: [...state.panes.slice(0, start), ...state.panes.slice(start + size)],
  }
}

export function dockLayout(width: number): DockLayout {
  const fits = maxVisiblePanes(width, DOCK_MIN_PANE)
  if (fits <= 1) return { cap: 1, overlay: true }
  return { cap: Math.min(DOCK_VISIBLE_CAP, fits - 1), overlay: false }
}

export function restoreDock(raw: string | null): DockState {
  if (!raw) return emptyDock
  const parsed: unknown = (() => {
    try {
      return JSON.parse(raw)
    } catch {
      return null
    }
  })()
  if (typeof parsed !== "object" || parsed === null) return emptyDock
  const val = parsed as Partial<Record<keyof DockState, unknown>>
  const ids = (list: unknown) =>
    Array.isArray(list) ? [...new Set(list.filter((id): id is string => typeof id === "string"))] : []
  const panes = ids(val.panes)
  const widths =
    typeof val.widths === "object" && val.widths !== null
      ? Object.fromEntries(
          Object.entries(val.widths).filter(
            (entry): entry is [string, number] => panes.includes(entry[0]) && typeof entry[1] === "number",
          ),
        )
      : {}
  return {
    panes,
    pinned: ids(val.pinned).filter((id) => panes.includes(id)),
    widths,
    ...(typeof val.selected === "string" && panes.includes(val.selected) ? { selected: val.selected } : {}),
  }
}
