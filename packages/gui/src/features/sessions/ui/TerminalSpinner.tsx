import { useSyncExternalStore } from "react"

const FRAMES = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"] as const
const FRAME_MS = 80

const listeners = new Set<() => void>()
let frame = 0
let timer: number | undefined

const stop = () => {
  if (timer === undefined) return
  window.clearInterval(timer)
  timer = undefined
}

const start = () => {
  if (timer !== undefined || document.hidden || listeners.size === 0) return
  timer = window.setInterval(() => {
    frame = (frame + 1) % FRAMES.length
    listeners.forEach((fn) => fn())
  }, FRAME_MS)
}

const onVisibility = () => (document.hidden ? stop() : start())

const subscribe = (fn: () => void) => {
  if (listeners.size === 0) document.addEventListener("visibilitychange", onVisibility)
  listeners.add(fn)
  start()
  return () => {
    listeners.delete(fn)
    if (listeners.size > 0) return
    stop()
    document.removeEventListener("visibilitychange", onVisibility)
  }
}

const snapshot = () => frame

export function TerminalSpinner({
  className = "inline-block w-3.5 select-none text-center text-[11px] leading-none",
}: {
  className?: string
}) {
  const idx = useSyncExternalStore(subscribe, snapshot, snapshot)

  return (
    <span aria-hidden className={className}>
      {FRAMES[idx]}
    </span>
  )
}
