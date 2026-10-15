import { createEffect, createSignal, onCleanup, type Accessor } from "solid-js"
import { PULSE, SPIN } from "./format"

export const TICK = 400

export function pulseAt(now: number, animate: boolean): string {
  return animate ? PULSE[Math.floor(now / TICK) % PULSE.length]! : PULSE[2]
}

/** The spinner frame for this tick; holds the first frame when animations are off. */
export function spinAt(now: number, animate: boolean): string {
  return animate ? SPIN[Math.floor(now / TICK) % SPIN.length]! : SPIN[0]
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
