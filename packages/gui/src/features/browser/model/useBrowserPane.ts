import { useCallback, useEffect, useRef, useState } from "react"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { capturePane, loadPane, navigatePane, readiness, type PaneSnapshot } from "./browserPane"
import type { BrowserPage } from "@supercode/client"

type Shot = { tabId: number; src: string }

export const useBrowserPane = (sessionID: string, open: boolean, transport?: SupercodeTransport) => {
  const [snap, setSnap] = useState<PaneSnapshot>({ reachable: true, pages: [] })
  const [shot, setShot] = useState<Shot>()
  const [error, setError] = useState("")
  const [busy, setBusy] = useState(false)
  const gen = useRef(0)
  const tp = useRef(transport ?? createSupercodeTransport())

  const refresh = useCallback(async () => {
    const n = ++gen.current
    const res = await loadPane(tp.current, sessionID, open)
    if (gen.current !== n) return
    setSnap(res)
  }, [sessionID, open])

  useEffect(() => {
    gen.current += 1
    setSnap({ reachable: true, pages: [] })
    setShot(undefined)
    setError("")
  }, [sessionID])

  useEffect(() => {
    void refresh()
    const onChange = () => void refresh()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    window.addEventListener("focus", onChange)
    return () => {
      gen.current += 1
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
      window.removeEventListener("focus", onChange)
    }
  }, [refresh])

  useEffect(() => {
    if (!shot || snap.error || !snap.status || readiness(snap.status) !== "ready") return
    if (!snap.pages.some((page) => page.id === shot.tabId)) setShot(undefined)
  }, [shot, snap])

  const run = useCallback(
    async (act: () => Promise<{ kind: "ok" } | { kind: "rejected"; message: string }>) => {
      setBusy(true)
      setError("")
      const out = await act()
      if (out.kind === "rejected") setError(out.message)
      setBusy(false)
      await refresh()
    },
    [refresh],
  )

  const navigate = useCallback(
    (url: string, target?: BrowserPage) => run(() => navigatePane(tp.current, sessionID, url, target)),
    [run, sessionID],
  )

  const capture = useCallback(
    (target?: BrowserPage) =>
      run(async () => {
        const out = await capturePane(tp.current, sessionID, target)
        if (out.kind === "ok") setShot({ tabId: out.tabId, src: out.src })
        return out
      }),
    [run, sessionID],
  )

  return { ...snap, shot, error, busy, refresh, navigate, capture }
}
