import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent } from "react"
import { ChevronLeft, MoreHorizontal, Pin, X } from "../../../shared/ui/icons"
import type { WorkerTranscript } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { DOCK_DEFAULT_WIDTH, DOCK_MIN_WIDTH, dockLayout, dockWindow } from "../model/workerDock"
import type { WorkerDockStore } from "../model/workerDockStore"
import { findWorker, workerLineage, type WorkerNode } from "../model/workerTree"
import type { WorkerTreeStore } from "../model/workerTreeStore"
import { transcriptRows, type TranscriptRow } from "../model/workerTranscript"
import { LABEL } from "./WorkerTree"

const POLL_MS = 3000
const NARROW_DEFAULT = 1280

type Loader = (id: string) => Promise<WorkerTranscript | null>

export function WorkerDock({
  rootID,
  tree,
  dock,
  loadTranscript,
  markViewed,
  onFocusRoot,
  width,
}: {
  rootID: string
  tree: WorkerTreeStore
  dock: WorkerDockStore
  loadTranscript: Loader
  markViewed(id: string, idle: number): Promise<void>
  onFocusRoot(): void
  width?: number
}) {
  const state = useSyncExternalStore(dock.subscribe, dock.get, dock.get)
  const treeState = useSyncExternalStore(tree.subscribe, tree.get, tree.get)
  const [measured, setMeasured] = useState(NARROW_DEFAULT)
  const [menu, setMenu] = useState(false)
  const ref = useRef<HTMLElement>(null)
  const scrolls = useRef(new Map<string, number>())
  const viewed = useRef(new Set<string>())
  const avail = width ?? measured
  useEffect(() => {
    const parent = ref.current?.parentElement
    if (!parent || width !== undefined || typeof ResizeObserver === "undefined") return
    const obs = new ResizeObserver(() => setMeasured(parent.clientWidth || NARROW_DEFAULT))
    obs.observe(parent)
    setMeasured(parent.clientWidth || NARROW_DEFAULT)
    return () => obs.disconnect()
  }, [width])
  const root = treeState.tree
  const selectedNode = root && state.selected ? findWorker(root, state.selected) : undefined
  useEffect(() => {
    if (!selectedNode?.unread || selectedNode.idle === undefined) return
    const key = `${selectedNode.id}:${selectedNode.idle}`
    if (viewed.current.has(key)) return
    void markViewed(selectedNode.id, selectedNode.idle)
      .then(() => {
        viewed.current.add(key)
        return tree.refresh()
      })
      .catch(() => undefined)
  }, [selectedNode?.id, selectedNode?.unread, selectedNode?.idle, markViewed, tree])
  const layout = dockLayout(avail)
  if (state.panes.length === 0 || (layout.overlay && state.selected === undefined)) return <aside ref={ref} hidden />
  const win = dockWindow(state, layout.cap)
  const lineage = root && state.selected ? workerLineage(root, state.selected) : []
  const back = () => {
    const prev = lineage.length > 1 ? lineage[lineage.length - 2]!.id : undefined
    if (prev && state.panes.includes(prev)) return dock.focus(prev)
    dock.focus(undefined)
    onFocusRoot()
  }
  return (
    <aside
      ref={ref}
      aria-label="Agent chats"
      data-overlay={layout.overlay}
      data-root={rootID}
      className={`flex min-h-0 min-w-0 flex-col border-l border-content/10 bg-background ${
        layout.overlay ? "absolute inset-0 z-10" : "shrink-0"
      }`}
      style={
        layout.overlay
          ? undefined
          : { flex: `0 1 ${win.visible.reduce((n, id) => n + (state.widths[id] ?? DOCK_DEFAULT_WIDTH), 0)}px` }
      }
    >
      <div className="flex shrink-0 items-center gap-1 border-b border-content/10 px-2 py-1 text-[11px] text-content/55">
        {layout.overlay && (
          <button type="button" aria-label="Back" data-dock-back onClick={back} className="flex items-center gap-0.5">
            <ChevronLeft className="size-3" />
            <span>{lineage.length > 1 ? lineage[lineage.length - 2]!.title : "Chat"}</span>
          </button>
        )}
        <nav aria-label="Agent lineage" className="flex min-w-0 flex-1 items-center gap-1 truncate">
          {lineage.map((node) => (
            <button
              key={node.id}
              type="button"
              aria-current={node.id === state.selected ? "page" : undefined}
              className="min-w-0 truncate"
              onClick={() => (node.id === rootID ? (dock.focus(undefined), onFocusRoot()) : dock.focus(node.id))}
            >
              {node.title}
            </button>
          ))}
        </nav>
        {win.overflow.length > 0 && (
          <div className="relative">
            <button
              type="button"
              aria-expanded={menu}
              aria-haspopup="menu"
              aria-label={`${win.overflow.length} more agent chats`}
              data-dock-overflow
              onClick={() => setMenu(!menu)}
              className="flex items-center gap-0.5 tabular-nums"
            >
              <MoreHorizontal className="size-3" />
              <span>{win.overflow.length}</span>
            </button>
            {menu && (
              <ul
                role="menu"
                className="absolute right-0 top-full z-20 min-w-40 rounded-md bg-background p-1 shadow-lg"
              >
                {win.overflow.map((id) => {
                  const node = root && findWorker(root, id)
                  return (
                    <li key={id} role="none">
                      <button
                        type="button"
                        role="menuitem"
                        data-overflow-item={id}
                        className="block w-full truncate px-2 py-1 text-left text-[12px] hover:bg-content/10"
                        onClick={() => {
                          setMenu(false)
                          dock.focus(id)
                        }}
                      >
                        {node ? node.title : "Unavailable agent"}
                      </button>
                    </li>
                  )
                })}
              </ul>
            )}
          </div>
        )}
      </div>
      {treeState.stale && (
        <p role="status" className="px-2 py-0.5 text-[11px] text-amber-400">
          Reconnecting. Showing the last known agents.
        </p>
      )}
      <div className="flex min-h-0 min-w-0 flex-1 flex-row overflow-x-auto">
        {win.visible.map((id) => (
          <WorkerPane
            key={id}
            id={id}
            node={root ? findWorker(root, id) : undefined}
            missing={treeState.status === "missing" || (!!root && !findWorker(root, id))}
            selected={id === state.selected}
            pinned={state.pinned.includes(id)}
            basis={state.widths[id] ?? DOCK_DEFAULT_WIDTH}
            scrolls={scrolls.current}
            loadTranscript={loadTranscript}
            onFocus={() => dock.focus(id)}
            onClose={() => dock.close(id)}
            onPin={() => dock.pin(id)}
            onResize={(next) => dock.resize(id, next)}
          />
        ))}
      </div>
    </aside>
  )
}

function WorkerPane({
  id,
  node,
  missing,
  selected,
  pinned,
  basis,
  scrolls,
  loadTranscript,
  onFocus,
  onClose,
  onPin,
  onResize,
}: {
  id: string
  node?: WorkerNode
  missing: boolean
  selected: boolean
  pinned: boolean
  basis: number
  scrolls: Map<string, number>
  loadTranscript: Loader
  onFocus(): void
  onClose(): void
  onPin(): void
  onResize(width: number): void
}) {
  const drag = useRef<{ x: number; w: number } | undefined>(undefined)
  const onSeparatorKey = (event: KeyboardEvent) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return
    event.preventDefault()
    onResize(basis + (event.key === "ArrowRight" ? 16 : -16))
  }
  return (
    <section
      role="region"
      aria-label={node?.title ?? "Unavailable agent"}
      data-pane={id}
      data-selected={selected}
      data-pinned={pinned}
      onFocusCapture={onFocus}
      className="relative flex min-h-0 min-w-0 flex-col border-r border-content/10 last:border-r-0"
      style={{ flex: `0 0 ${basis}px`, minWidth: DOCK_MIN_WIDTH }}
    >
      <header className="flex shrink-0 items-center gap-1.5 px-2 py-1 text-[12px]">
        <span className="min-w-0 flex-1 truncate font-medium text-content/80">
          {node?.title ?? "Unavailable agent"}
        </span>
        {node && <span className="shrink-0 text-[11px] text-content/45">{LABEL[node.status]}</span>}
        <button
          type="button"
          aria-pressed={pinned}
          aria-label={pinned ? "Unpin chat" : "Pin chat"}
          onClick={onPin}
          className={pinned ? "text-accent" : "text-content/45"}
        >
          <Pin className="size-3" strokeWidth={1.75} />
        </button>
        <button type="button" aria-label="Close chat" onClick={onClose} className="text-content/45">
          <X className="size-3" strokeWidth={1.75} />
        </button>
      </header>
      {missing ? (
        <p role="alert" className="px-3 py-2 text-[12px] text-content/55">
          This agent is no longer available.
        </p>
      ) : (
        <WorkerTranscriptView
          id={id}
          stamp={`${node?.updated}:${node?.status}`}
          running={node?.status === "running"}
          scrolls={scrolls}
          loadTranscript={loadTranscript}
        />
      )}
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize chat"
        aria-valuenow={basis}
        tabIndex={0}
        onKeyDown={onSeparatorKey}
        onPointerDown={(event) => {
          drag.current = { x: event.clientX, w: basis }
          event.currentTarget.setPointerCapture?.(event.pointerId)
        }}
        onPointerMove={(event) => {
          if (drag.current) onResize(drag.current.w + event.clientX - drag.current.x)
        }}
        onPointerUp={() => (drag.current = undefined)}
        className="absolute inset-y-0 -right-0.5 w-1 cursor-col-resize outline-none focus-visible:bg-accent/50"
      />
    </section>
  )
}

type View = { status: "loading" | "ready" | "missing" | "error"; rows: TranscriptRow[] }

function WorkerTranscriptView({
  id,
  stamp,
  running,
  scrolls,
  loadTranscript,
}: {
  id: string
  stamp: string
  running: boolean
  scrolls: Map<string, number>
  loadTranscript: Loader
}) {
  const [view, setView] = useState<View>({ status: "loading", rows: [] })
  const [retry, setRetry] = useState(0)
  const box = useRef<HTMLDivElement>(null)
  const restored = useRef(false)
  useEffect(() => {
    let live = true
    const load = () =>
      loadTranscript(id).then(
        (res) => {
          if (!live) return
          setView(res ? { status: "ready", rows: transcriptRows(res.messages) } : { status: "missing", rows: [] })
        },
        () => live && setView((prev) => ({ status: "error", rows: prev.rows })),
      )
    void load()
    if (!running) return () => void (live = false)
    const timer = setInterval(() => void load(), POLL_MS)
    return () => {
      live = false
      clearInterval(timer)
    }
  }, [id, stamp, running, retry, loadTranscript])
  useLayoutEffect(() => {
    const el = box.current
    if (!el || view.status !== "ready") return
    if (!restored.current) {
      restored.current = true
      const saved = scrolls.get(id)
      if (saved !== undefined) return void (el.scrollTop = saved)
    }
    el.scrollTop = el.scrollHeight
  }, [view.rows.length, view.status, id, scrolls])
  if (view.status === "missing")
    return (
      <p role="alert" className="px-3 py-2 text-[12px] text-content/55">
        This agent is no longer available.
      </p>
    )
  return (
    <div
      ref={box}
      data-transcript={id}
      tabIndex={0}
      onScroll={(event) => scrolls.set(id, event.currentTarget.scrollTop)}
      className="min-h-0 flex-1 overflow-y-auto px-3 py-2 text-[12px]"
    >
      {view.status === "loading" && <p className="text-content/45">Loading chat</p>}
      {view.status === "error" && (
        <p role="alert" className="mb-2 text-amber-400">
          Could not load this chat.{" "}
          <button type="button" className="underline" onClick={() => setRetry(retry + 1)}>
            Retry
          </button>
        </p>
      )}
      {view.rows.map((row) => (
        <div
          key={row.id}
          data-row={row.kind}
          className={`mb-2 whitespace-pre-wrap break-words ${
            row.kind === "user" ? "text-content" : row.kind === "assistant" ? "text-content/85" : "text-content/55"
          }`}
        >
          {row.tool && (
            <span data-tool-status={row.tool.status} className="mr-1.5 font-mono text-[11px]">
              {row.tool.name} ({row.tool.status})
            </span>
          )}
          {row.text}
        </div>
      ))}
    </div>
  )
}
