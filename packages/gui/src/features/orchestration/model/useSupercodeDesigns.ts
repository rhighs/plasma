import type { WorkflowDesign } from "@supercode/client"
import { useCallback, useEffect, useRef, useState } from "react"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

export const useSupercodeDesigns = (sessionID: string | undefined, transport?: SupercodeTransport) => {
  const [designs, setDesigns] = useState<WorkflowDesign[]>([])
  const [stale, setStale] = useState(false)
  const gen = useRef(0)
  const tp = useRef(transport ?? createSupercodeTransport())

  const reload = useCallback(async () => {
    if (!sessionID) return
    const n = ++gen.current
    const res = await tp.current.workflowDesigns(sessionID).then(
      (val) => ({ val }),
      () => ({ val: undefined }),
    )
    if (gen.current !== n) return
    if (res.val) setDesigns(res.val)
    setStale(res.val === undefined)
  }, [sessionID])

  useEffect(() => {
    gen.current += 1
    setDesigns([])
    setStale(false)
    if (!sessionID) return
    void reload()
    const onChange = () => void reload()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    window.addEventListener("focus", onChange)
    return () => {
      gen.current += 1
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
      window.removeEventListener("focus", onChange)
    }
  }, [sessionID, reload])

  return { designs, stale, reload, transport: tp.current }
}
