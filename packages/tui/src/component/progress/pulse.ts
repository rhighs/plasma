import { createEffect, createSignal, onCleanup, type Accessor } from "solid-js"
import { PULSE } from "./format"

export const TICK = 400

export function pulseAt(now: number, animate: boolean): string {
  return animate ? PULSE[Math.floor(now / TICK) % PULSE.length]! : PULSE[2]
}

export function useNow(active: Accessor<boolean>, ms = TICK): Accessor<number> {
  const [now, setNow] = createSignal(Date.now())
  createEffect(() => {
    if (!active()) return
    setNow(Date.now())
    const timer = setInterval(() => setNow(Date.now()), ms)
    onCleanup(() => clearInterval(timer))
  })
  return now
}

export function seconds(ms: number): number {
  return Math.floor(Math.max(0, ms) / 1000) * 1000
}
