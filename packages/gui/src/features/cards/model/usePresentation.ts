import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import type { PresentationDescriptor } from "@supercode/client"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { createActionRunner, newer, type PresentationApi, type PresentationNav } from "./presentation"

const ACTIVE_MS = 2000
const IDLE_MS = 8000

export function usePresentation(opts: {
  sessionID: string
  api?: PresentationApi
  onNavigate(nav: PresentationNav): void
}) {
  const [desc, setDesc] = useState<PresentationDescriptor>()
  const [stale, setStale] = useState(false)
  const gen = useRef(0)
  const cur = useRef<PresentationDescriptor | undefined>(undefined)
  const nav = useRef(opts.onNavigate)
  nav.current = opts.onNavigate
  const api = useMemo(() => opts.api ?? createSupercodeTransport(), [opts.api])

  const refresh = useCallback(async () => {
    const n = ++gen.current
    const res = await api.presentation(opts.sessionID).then(
      (val) => ({ val }),
      () => ({ val: undefined }),
    )
    if (gen.current !== n) return
    setStale(res.val === undefined)
    if (!res.val) return
    const next = newer(cur.current, res.val)
    cur.current = next
    setDesc(next)
  }, [api, opts.sessionID])

  const pending = desc?.card.status === "pending"

  useEffect(() => {
    gen.current += 1
    cur.current = undefined
    setDesc(undefined)
    setStale(false)
  }, [opts.sessionID])

  useEffect(() => {
    void refresh()
    const timer = setInterval(() => void refresh(), pending ? ACTIVE_MS : IDLE_MS)
    const onChange = () => void refresh()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    window.addEventListener("focus", onChange)
    return () => {
      gen.current += 1
      clearInterval(timer)
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
      window.removeEventListener("focus", onChange)
    }
  }, [refresh, pending])

  const run = useMemo(
    () =>
      createActionRunner({
        api,
        sessionID: opts.sessionID,
        current: () => cur.current,
        onNavigate: (val) => nav.current(val),
        onStale: () => void refresh(),
      }),
    [api, opts.sessionID, refresh],
  )

  return { desc, stale, run }
}
