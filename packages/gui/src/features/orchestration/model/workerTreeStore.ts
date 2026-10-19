import { buildWorkerTree, type WorkerNode, type WorkerSource } from "./workerTree"

export type WorkerSnapshotSource = {
  sources: WorkerSource[]
  running: string[]
  approvals: string[]
}

export type WorkerTreeState = {
  status: "loading" | "ready" | "missing"
  tree?: WorkerNode
  stale: boolean
  error?: string
}

export type WorkerTreeStore = {
  get(): WorkerTreeState
  subscribe(fn: () => void): () => void
  refresh(): Promise<void>
}

export function createWorkerTreeStore(
  snapshot: (rootID: string) => Promise<WorkerSnapshotSource | null>,
  rootID: string,
): WorkerTreeStore {
  let state: WorkerTreeState = { status: "loading", stale: false }
  let inflight: Promise<void> | undefined
  const subs = new Set<() => void>()
  const set = (next: WorkerTreeState) => {
    state = next
    subs.forEach((fn) => fn())
  }
  const load = async () => {
    const res = await snapshot(rootID).catch((err: unknown) => (err instanceof Error ? err : new Error(String(err))))
    if (res instanceof Error) {
      set({ ...state, stale: true, error: res.message })
      return
    }
    if (!res) {
      set({ status: "missing", stale: false })
      return
    }
    const tree = buildWorkerTree(rootID, res.sources, {
      running: new Set(res.running),
      approvals: new Set(res.approvals),
    })
    set(tree ? { status: "ready", tree, stale: false } : { status: "missing", stale: false })
  }
  return {
    get: () => state,
    subscribe(fn) {
      subs.add(fn)
      return () => void subs.delete(fn)
    },
    refresh() {
      inflight ??= load().finally(() => {
        inflight = undefined
      })
      return inflight
    },
  }
}
