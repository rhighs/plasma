import { useEffect, useRef } from "react"

export function useVisibleInterval(fn: () => void, ms: number, enabled = true): void {
  const ref = useRef(fn)
  ref.current = fn

  useEffect(() => {
    if (!enabled) return
    let timer: number | undefined
    const stop = () => {
      if (timer === undefined) return
      window.clearInterval(timer)
      timer = undefined
    }
    const start = () => {
      if (timer !== undefined || document.hidden) return
      timer = window.setInterval(() => ref.current(), ms)
    }
    const onVis = () => {
      if (document.hidden) return stop()
      ref.current()
      start()
    }
    start()
    document.addEventListener("visibilitychange", onVis)
    return () => {
      stop()
      document.removeEventListener("visibilitychange", onVis)
    }
  }, [ms, enabled])
}
