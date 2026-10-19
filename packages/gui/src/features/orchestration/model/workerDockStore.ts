import {
  closePane,
  emptyDock,
  focusWorker,
  openWorker,
  resizePane,
  restoreDock,
  togglePin,
  type DockState,
} from "./workerDock"
import type { WorkerNode } from "./workerTree"
import { createWorkerTreeStore, type WorkerSnapshotSource, type WorkerTreeStore } from "./workerTreeStore"

export type WorkerDockStore = {
  get(): DockState
  subscribe(fn: () => void): () => void
  open(tree: WorkerNode, id: string): void
  focus(id: string | undefined): void
  close(id: string): void
  pin(id: string): void
  resize(id: string, width: number): void
}

const storageKey = (rootID: string) => `supercode:worker-dock:${rootID}`

function read(rootID: string): DockState {
  try {
    return restoreDock(localStorage.getItem(storageKey(rootID)))
  } catch {
    return emptyDock
  }
}

function write(rootID: string, state: DockState) {
  try {
    localStorage.setItem(storageKey(rootID), JSON.stringify(state))
  } catch {}
}

export function createWorkerDockStore(rootID: string): WorkerDockStore {
  let state = read(rootID)
  const subs = new Set<() => void>()
  const set = (next: DockState) => {
    if (next === state) return
    state = next
    write(rootID, state)
    subs.forEach((fn) => fn())
  }
  return {
    get: () => state,
    subscribe(fn) {
      subs.add(fn)
      return () => void subs.delete(fn)
    },
    open: (tree, id) => set(openWorker(state, tree, id)),
    focus: (id) => set(focusWorker(state, id)),
    close: (id) => set(closePane(state, id)),
    pin: (id) => set(togglePin(state, id)),
    resize: (id, width) => set(resizePane(state, id, width)),
  }
}

const docks = new Map<string, WorkerDockStore>()
const trees = new Map<string, WorkerTreeStore>()

export function workerDock(rootID: string): WorkerDockStore {
  const hit = docks.get(rootID)
  if (hit) return hit
  const made = createWorkerDockStore(rootID)
  docks.set(rootID, made)
  return made
}

export function sharedWorkerTree(
  rootID: string,
  snapshot: (rootID: string) => Promise<WorkerSnapshotSource | null>,
): WorkerTreeStore {
  const hit = trees.get(rootID)
  if (hit) return hit
  const made = createWorkerTreeStore(snapshot, rootID)
  trees.set(rootID, made)
  return made
}

export function resetWorkerDocks() {
  docks.clear()
  trees.clear()
}
