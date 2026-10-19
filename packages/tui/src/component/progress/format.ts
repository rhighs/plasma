export type Mark = "pending" | "active" | "done" | "failed"

export const GLYPH: Record<Mark, string> = { pending: "○", active: "◐", done: "✓", failed: "×" }

export const PULSE = ["·", "•", "◐", "•"] as const

/** The in-flight spinner: a half circle turning clockwise, one frame per tick. */
export const SPIN = ["◐", "◓", "◑", "◒"] as const

export const SEP = " · "

export function formatCost(cost?: number): string {
  if (!cost || !(cost > 0)) return ""
  const text = cost.toFixed(2)
  return text === "0.00" ? "<$0.01" : `$${text}`
}

const pad = (n: number) => String(n).padStart(2, "0")

export function clock(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000))
  if (s < 60) return `${s}s`
  const m = Math.floor(s / 60)
  if (m < 60) return s % 60 ? `${m}m${pad(s % 60)}` : `${m}m`
  const h = Math.floor(m / 60)
  return m % 60 ? `${h}h${pad(m % 60)}` : `${h}h`
}

/** How long ago something happened, in the shortest unit that still reads: `now`, `12m`, `3h`, `2d`. */
export function ago(timestamp: number, now = Date.now()): string {
  const minutes = Math.floor((now - timestamp) / 60_000)
  if (minutes < 1) return "now"
  if (minutes < 60) return `${minutes}m`
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return `${hours}h`
  const days = Math.floor(hours / 24)
  if (days < 30) return `${days}d`
  const months = Math.floor(days / 30)
  if (months < 12) return `${months}mo`
  return `${Math.floor(days / 365)}y`
}

const short = (x: number) => (x >= 100 ? String(Math.round(x)) : x.toFixed(1).replace(/\.0$/, ""))

export function count(n: number): string {
  if (n < 1000) return String(n)
  if (n < 1_000_000) return `${short(n / 1000)}k`
  return `${short(n / 1_000_000)}m`
}
