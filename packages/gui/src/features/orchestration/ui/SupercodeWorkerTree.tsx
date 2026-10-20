import { useEffect, useSyncExternalStore } from "react"
import { getHarness } from "../../../integrations/harness/core/registry"
import { sharedWorkerTree, workerDock } from "../model/workerDockStore"
import { WorkerTree } from "./WorkerTree"

const POLL_MS = 4000

export const supercodeWorkerTree = (rootID: string) =>
  sharedWorkerTree(rootID, async (id) => (await getHarness("supercode")?.workerSnapshot?.(id)) ?? null)

export function SupercodeWorkerTree({ rootID, onSelectRoot }: { rootID: string; onSelectRoot(): void }) {
  const store = supercodeWorkerTree(rootID)
  const dock = workerDock(rootID)
  const state = useSyncExternalStore(store.subscribe, store.get, store.get)
  const docked = useSyncExternalStore(dock.subscribe, dock.get, dock.get)
  useEffect(() => {
    void store.refresh()
    const timer = setInterval(() => void store.refresh(), POLL_MS)
    return () => clearInterval(timer)
  }, [store])
  if (!state.tree?.children.length) return null
  const tree = state.tree
  return (
    <WorkerTree
      rootID={rootID}
      store={store}
      selectedID={docked.selected ?? rootID}
      onSelect={(node) => {
        onSelectRoot()
        if (node.id === rootID) return dock.focus(undefined)
        dock.open(tree, node.id)
      }}
    />
  )
}
