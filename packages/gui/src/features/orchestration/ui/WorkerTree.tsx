import { useEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent } from "react"
import { Check, ChevronDown, ChevronRight, CircleAlert } from "../../../shared/ui/icons"
import { TerminalSpinner } from "../../sessions/ui/TerminalSpinner"
import type { WorkerTreeStore } from "../model/workerTreeStore"
import {
  findWorker,
  flattenWorkerTree,
  paneChain,
  restoreWorkerView,
  ROW_HEIGHT,
  VIEWPORT,
  VIRTUAL_AT,
  windowRows,
  toggleWorker,
  workerLineage,
  type WorkerNode,
  type WorkerStatus,
  type WorkerView,
} from "../model/workerTree"

export const LABEL: Record<WorkerStatus, string> = {
  running: "Working",
  approval: "Needs approval",
  failed: "Failed",
  interrupted: "Interrupted",
  done: "Done",
  idle: "Idle",
}

const storageKey = (rootID: string) => `supercode:worker-tree:${rootID}`

function readView(rootID: string, root: WorkerNode): WorkerView {
  try {
    return restoreWorkerView(localStorage.getItem(storageKey(rootID)), root)
  } catch {
    return { collapsed: [] }
  }
}

function writeView(rootID: string, view: WorkerView) {
  try {
    localStorage.setItem(storageKey(rootID), JSON.stringify(view))
  } catch {}
}

export function WorkerTree({
  rootID,
  store,
  selectedID,
  onSelect,
  pollMs,
}: {
  rootID: string
  store: WorkerTreeStore
  selectedID?: string
  onSelect(node: WorkerNode): void
  pollMs?: number
}) {
  const state = useSyncExternalStore(store.subscribe, store.get, store.get)
  const [view, setView] = useState<WorkerView>({ collapsed: [] })
  const [focusID, setFocusID] = useState<string>()
  const [scrollTop, setScrollTop] = useState(0)
  const restored = useRef(false)
  const refs = useRef(new Map<string, HTMLDivElement>())
  const box = useRef<HTMLDivElement>(null)
  const pending = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (!pending.current) return
    const el = refs.current.get(pending.current)
    if (!el) return
    pending.current = undefined
    el.focus()
  })
  useEffect(() => {
    void store.refresh()
    if (!pollMs) return
    const timer = setInterval(() => void store.refresh(), pollMs)
    return () => clearInterval(timer)
  }, [store, pollMs])
  useEffect(() => {
    if (restored.current || !state.tree) return
    restored.current = true
    setView(readView(rootID, state.tree))
  }, [rootID, state.tree])
  if (state.status === "missing")
    return (
      <p role="alert" className="px-2 py-1 text-[11px] text-content/45">
        This session is no longer available.
      </p>
    )
  if (!state.tree) return <p className="px-2 py-1 text-[11px] text-content/45">Loading agents</p>
  const tree = state.tree
  const rows = flattenWorkerTree(tree, view, selectedID)
  const lineage = new Set(selectedID ? workerLineage(tree, selectedID).map((node) => node.id) : [])
  const setCollapsed = (id: string, expanded: boolean) => {
    const next = toggleWorker(view, id, expanded)
    setView(next)
    writeView(rootID, next)
  }
  const virtual = rows.length > VIRTUAL_AT
  const win = virtual ? windowRows(rows.length, scrollTop) : { start: 0, end: rows.length }
  const focus = (id: string) => {
    setFocusID(id)
    const el = refs.current.get(id)
    if (el) return el.focus()
    const at = rows.findIndex((row) => row.node.id === id)
    if (at < 0 || !box.current) return
    pending.current = id
    box.current.scrollTop = Math.max(0, at * ROW_HEIGHT - VIEWPORT / 2)
    setScrollTop(box.current.scrollTop)
  }
  const onKey = (event: KeyboardEvent, idx: number) => {
    const row = rows[idx]!
    const move = (to: number) => {
      event.preventDefault()
      const target = rows[Math.min(rows.length - 1, Math.max(0, to))]
      if (target) focus(target.node.id)
    }
    if (event.key === "ArrowDown") return move(idx + 1)
    if (event.key === "ArrowUp") return move(idx - 1)
    if (event.key === "Home") return move(0)
    if (event.key === "End") return move(rows.length - 1)
    if (event.key === "ArrowRight") {
      event.preventDefault()
      if (row.node.children.length === 0) return
      if (!row.expanded) return setCollapsed(row.node.id, false)
      return focus(row.node.children[0]!.id)
    }
    if (event.key === "ArrowLeft") {
      event.preventDefault()
      if (row.expanded) return setCollapsed(row.node.id, true)
      if (row.node.parentID) focus(row.node.parentID)
      return
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault()
      onSelect(row.node)
    }
  }
  const tabID = [focusID, selectedID].find((id) => rows.some((row) => row.node.id === id)) ?? tree.id
  const tabAt = rows.findIndex((row) => row.node.id === tabID)
  const tabHidden = virtual && (tabAt < win.start || tabAt >= win.end)
  return (
    <div>
      {state.stale && (
        <p role="status" className="px-2 py-0.5 text-[11px] text-amber-400">
          Reconnecting. Showing the last known agents.
        </p>
      )}
      <div
        ref={box}
        data-virtual={virtual}
        tabIndex={tabHidden ? 0 : undefined}
        onFocus={(event) => {
          if (event.target === event.currentTarget) focus(tabID)
        }}
        onScroll={virtual ? (event) => setScrollTop(event.currentTarget.scrollTop) : undefined}
        style={virtual ? { maxHeight: VIEWPORT, overflowY: "auto" } : undefined}
      >
        <div
          role="tree"
          aria-label="Agent hierarchy"
          className="flex flex-col gap-px"
          style={
            virtual
              ? { paddingTop: win.start * ROW_HEIGHT, paddingBottom: (rows.length - win.end) * ROW_HEIGHT }
              : undefined
          }
        >
          {rows.slice(win.start, win.end).map((row, at) => {
            const idx = win.start + at
            const node = row.node
            const selected = node.id === selectedID
            const unread = node.unread && !selected
            const alert = node.status === "approval" || node.status === "failed" || node.status === "interrupted"
            return (
              <div
                key={node.id}
                ref={(el) => {
                  if (el) refs.current.set(node.id, el)
                  else refs.current.delete(node.id)
                }}
                role="treeitem"
                tabIndex={node.id === tabID ? 0 : -1}
                aria-level={node.depth + 1}
                aria-setsize={virtual ? rows.length : undefined}
                aria-posinset={virtual ? idx + 1 : undefined}
                aria-selected={selected}
                aria-expanded={node.children.length > 0 ? row.expanded : undefined}
                data-worker={node.id}
                data-status={node.status}
                data-unread={unread}
                data-lineage={!selected && lineage.has(node.id)}
                onFocus={() => setFocusID(node.id)}
                onKeyDown={(event) => onKey(event, idx)}
                onClick={() => onSelect(node)}
                style={{ paddingLeft: 8 + node.depth * 14, ...(virtual ? { height: ROW_HEIGHT } : {}) }}
                className={`flex min-w-0 cursor-pointer items-center gap-1.5 rounded-md py-1 pr-2 text-left outline-none focus-visible:ring-1 focus-visible:ring-accent/50 ${
                  selected ? "bg-selection" : lineage.has(node.id) ? "bg-content/5" : "hover:bg-content/10"
                }`}
              >
                <button
                  type="button"
                  tabIndex={-1}
                  aria-label={row.expanded ? `Collapse ${node.title}` : `Expand ${node.title}`}
                  disabled={node.children.length === 0}
                  className="grid size-3.5 shrink-0 place-items-center text-content/45 disabled:invisible"
                  onClick={(event) => {
                    event.stopPropagation()
                    setCollapsed(node.id, row.expanded)
                  }}
                >
                  {row.expanded ? <ChevronDown className="size-3" /> : <ChevronRight className="size-3" />}
                </button>
                <span
                  className={`min-w-0 flex-1 truncate text-[12px] ${unread ? "font-semibold" : ""} text-content/80`}
                >
                  {node.title}
                </span>
                {!row.expanded && (row.rollup.approval > 0 || row.rollup.unread > 0 || row.rollup.running > 0) && (
                  <span className="shrink-0 text-[10px] tabular-nums text-content/45" data-rollup>
                    {row.rollup.approval > 0
                      ? `${row.rollup.approval} approval`
                      : `${row.rollup.running + row.rollup.unread} active`}
                  </span>
                )}
                {unread && <span aria-label="Unread" className="size-1.5 shrink-0 rounded-full bg-accent" />}
                <span
                  className={`flex shrink-0 items-center gap-1 text-[11px] ${alert ? "text-amber-400" : "text-content/45"}`}
                >
                  {alert ? (
                    <CircleAlert className="size-3" strokeWidth={1.75} />
                  ) : node.status === "running" ? (
                    <TerminalSpinner className="inline-block w-3 select-none text-center text-[11px] leading-none text-accent" />
                  ) : node.status === "done" ? (
                    <Check className="size-3 text-emerald-400" strokeWidth={2.25} />
                  ) : null}
                  <span>{LABEL[node.status]}</span>
                </span>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}

export function WorkerBreadcrumbs({
  tree,
  selectedID,
  maxPanes,
  onSelect,
}: {
  tree: WorkerNode
  selectedID: string
  maxPanes: number
  onSelect(node: WorkerNode): void
}) {
  if (!findWorker(tree, selectedID)) return null
  const chain = paneChain(tree, selectedID, maxPanes)
  const parent = chain.hidden.at(-1)
  return (
    <nav aria-label="Agent lineage" className="flex min-w-0 items-center gap-1 text-[11px] text-content/55">
      {parent && (
        <button type="button" aria-label={`Back to ${parent.title}`} onClick={() => onSelect(parent)}>
          {chain.hidden.length > 1 ? `... ${chain.hidden.length} above` : "Back"}
        </button>
      )}
      {chain.visible.map((node) => (
        <button
          key={node.id}
          type="button"
          aria-current={node.id === selectedID ? "page" : undefined}
          className="min-w-0 truncate"
          onClick={() => onSelect(node)}
        >
          {node.title}
        </button>
      ))}
    </nav>
  )
}
