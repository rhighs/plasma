import { useCallback, useEffect, useRef, useState } from "react"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

export const confirmUltracode = async (
  transport: Pick<SupercodeTransport, "setSessionUltracode" | "sessionUltracode">,
  sessionID: string,
  on: boolean,
): Promise<boolean> => {
  await transport.setSessionUltracode(sessionID, on)
  const actual = await transport.sessionUltracode(sessionID)
  if (actual !== on) throw new Error("The server did not confirm the Ultracode change")
  return actual
}

export type UltracodeState = { on: boolean; known: boolean; busy: boolean; error: string }

const POLL_MS = 5000

export const useSupercodeUltracode = (sessionID: string | undefined, transport?: SupercodeTransport) => {
  const [state, setState] = useState<UltracodeState>({ on: false, known: false, busy: false, error: "" })
  const gen = useRef(0)
  const tp = useRef(transport ?? createSupercodeTransport())

  const refresh = useCallback(async () => {
    if (!sessionID) return
    const n = ++gen.current
    const on = await tp.current.sessionUltracode(sessionID).catch(() => undefined)
    if (gen.current !== n) return
    setState((s) => (on === undefined ? { ...s, known: false } : { ...s, on, known: true }))
  }, [sessionID])

  useEffect(() => {
    gen.current += 1
    setState({ on: false, known: false, busy: false, error: "" })
    if (!sessionID) return
    void refresh()
    const timer = setInterval(() => void refresh(), POLL_MS)
    const onChange = () => void refresh()
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
    window.addEventListener("focus", onChange)
    return () => {
      gen.current += 1
      clearInterval(timer)
      window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onChange)
      window.removeEventListener("focus", onChange)
    }
  }, [sessionID, refresh])

  const set = useCallback(
    async (on: boolean) => {
      if (!sessionID) return
      gen.current += 1
      setState((s) => ({ ...s, busy: true, error: "" }))
      const res = await confirmUltracode(tp.current, sessionID, on).then(
        (val) => ({ val }),
        (err: unknown) => ({ err: err instanceof Error ? err.message : "Ultracode change failed" }),
      )
      setState((s) =>
        "val" in res ? { ...s, on: res.val, known: true, busy: false } : { ...s, busy: false, error: res.err },
      )
    },
    [sessionID],
  )

  return { ...state, set, refresh }
}
