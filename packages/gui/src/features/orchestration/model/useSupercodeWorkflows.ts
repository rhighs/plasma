import { useCallback, useEffect, useRef, useState } from "react"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
  type SupercodeWorkflowAction,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { controlRun, loadSnapshot, runActive, type WorkflowSnapshot } from "./supercodeWorkflow"

const ACTIVE_MS = 2000
const IDLE_MS = 8000

export const useSupercodeWorkflows = (sessionID: string | undefined, transport?: SupercodeTransport) => {
  const [snap, setSnap] = useState<WorkflowSnapshot>({ runs: [] })
  const [selected, setSelected] = useState<string>()
  const [stale, setStale] = useState(false)
  const [error, setError] = useState("")
  const gen = useRef(0)
  const tp = useRef(transport ?? createSupercodeTransport())

  const refresh = useCallback(async () => {
    if (!sessionID) return
    const n = ++gen.current
    const res = await loadSnapshot(tp.current, sessionID, selected).then(
      (val) => ({ val }),
      () => ({ val: undefined }),
    )
    if (gen.current !== n) return
    if (res.val) setSnap(res.val)
    setStale(res.val === undefined)
  }, [sessionID, selected])

  const active = snap.runs.some((r) => runActive(r.status))

  useEffect(() => {
    gen.current += 1
    setSnap({ runs: [] })
    setSelected(undefined)
    setStale(false)
    setError("")
  }, [sessionID])

  useEffect(() => {
    if (!sessionID) return
    void refresh()
    const timer = setInterval(() => void refresh(), active ? ACTIVE_MS : IDLE_MS)
    const onChange = () => void refresh()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    window.addEventListener("focus", onChange)
    return () => {
      gen.current += 1
      clearInterval(timer)
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
      window.removeEventListener("focus", onChange)
    }
  }, [sessionID, refresh, active])

  const act = useCallback(
    async (runID: string, action: SupercodeWorkflowAction) => {
      const run = snap.runs.find((r) => r.id === runID)
      if (!run) return
      setError("")
      const out = await controlRun(tp.current, run, action)
      if (out.kind === "rejected") setError(out.message)
      await refresh()
    },
    [snap.runs, refresh],
  )

  return { ...snap, selected: snap.detail?.run.id ?? selected, select: setSelected, stale, error, act, refresh }
}
