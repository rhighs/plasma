import { useEffect } from "react"
import { getHarness } from "../../../integrations/harness/core/registry"
import { workerDock } from "../model/workerDockStore"
import { WorkerDock } from "./WorkerDock"
import { supercodeWorkerTree } from "./SupercodeWorkerTree"

const POLL_MS = 4000

const loadTranscript = async (id: string) => (await getHarness("supercode")?.workerTranscript?.(id)) ?? null

const markViewed = async (id: string, idle: number) =>
  void (await getHarness("supercode")?.markWorkerViewed?.(id, idle))

export function SupercodeWorkerDock({
  rootID,
  onFocusRoot,
  width,
}: {
  rootID: string
  onFocusRoot(): void
  width?: number
}) {
  const tree = supercodeWorkerTree(rootID)
  useEffect(() => {
    void tree.refresh()
    const timer = setInterval(() => void tree.refresh(), POLL_MS)
    return () => clearInterval(timer)
  }, [tree])
  return (
    <WorkerDock
      rootID={rootID}
      tree={tree}
      dock={workerDock(rootID)}
      loadTranscript={loadTranscript}
      markViewed={markViewed}
      onFocusRoot={onFocusRoot}
      width={width}
    />
  )
}
