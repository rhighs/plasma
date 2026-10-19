import { useEffect, useMemo, useSyncExternalStore } from "react"
import { getHarness } from "../../../integrations/harness/core/registry"
import { createWorkerTreeStore } from "../model/workerTreeStore"
import { WorkerTree } from "./WorkerTree"

const POLL_MS = 4000

export function SupercodeWorkerTree({ rootID, onSelectRoot }: { rootID: string; onSelectRoot(): void }) {
  const store = useMemo(
    () => createWorkerTreeStore(async (id) => (await getHarness("supercode")?.workerSnapshot?.(id)) ?? null, rootID),
    [rootID],
  )
  const state = useSyncExternalStore(store.subscribe, store.get, store.get)
  useEffect(() => {
    void store.refresh()
    const timer = setInterval(() => void store.refresh(), POLL_MS)
    return () => clearInterval(timer)
  }, [store])
  if (!state.tree?.children.length) return null
  return (
    <WorkerTree
      rootID={rootID}
      store={store}
      selectedID={rootID}
      onSelect={(node) => {
        if (node.id === rootID) onSelectRoot()
      }}
    />
  )
}
