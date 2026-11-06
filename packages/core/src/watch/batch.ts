export * as WatchBatch from "./batch.js"

/**
 * Pure assembly for watcher output batches. A watcher matches raw output lines,
 * normalises each into a signature, and collapses repeats into per-signature
 * counts; one window of matches becomes one bounded item.
 */

/** Characters kept from a raw line surfaced in an item. */
export const LINE_LIMIT = 500
/** Characters kept from a normalised signature. */
export const SIGNATURE_LIMIT = 160
/** Distinct signatures rendered in one item; the rest collapse into a count. */
export const SIGNATURE_COUNT = 10
/** Matching lines admitted per rolling minute before later windows are suppressed. */
export const LINES_PER_MINUTE = 200
export const MINUTE_MS = 60_000

const ANSI = /\x1b\[[0-9;?]*[A-Za-z]/g
const OSC = /\x1b\][^\x07]*\x07/g
const ISO_TIMESTAMP = /\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?Z?/g
const CLOCK_TIMESTAMP = /\b\d{1,2}:\d{2}:\d{2}(?:[.,]\d+)?\b/g
const HEX_WITH_PREFIX = /\b0x[0-9a-fA-F]+\b/g
// Bare hex collapses as an id only when it contains a digit, so words spelled
// from a-f ("decade", "faded") stay readable.
const HEX_ID = /\b(?=[0-9a-fA-F]*\d)[0-9a-fA-F]{8,}\b/g
const NUMBER = /\b\d+\b/g

export const limit = (line: string, max = LINE_LIMIT) => (line.length <= max ? line : `${line.slice(0, max - 1)}…`)

/** Value-independent form of a raw line: ANSI stripped, varying values collapsed to placeholders. */
export const normalize = (line: string) =>
  line
    .replace(ANSI, "")
    .replace(OSC, "")
    .replace(ISO_TIMESTAMP, "<ts>")
    .replace(CLOCK_TIMESTAMP, "<ts>")
    .replace(HEX_WITH_PREFIX, "<hex>")
    .replace(HEX_ID, "<hex>")
    .replace(NUMBER, "<n>")
    .replace(/\s+/g, " ")
    .trim()

/** A normalised line the batch groups by, bounded so one line cannot dominate an item. */
export const signature = (line: string) => limit(normalize(line), SIGNATURE_LIMIT)

export type Count = {
  readonly signature: string
  readonly count: number
}

export type State = {
  /** When the current window opened; the flush happens one window later. Idle windows re-open. */
  readonly windowStartedAt: number
  readonly lines: number
  readonly first: string
  readonly counts: ReadonlyArray<Count>
  /** Lines dropped by the minute budget, reported on the next admitted item. */
  readonly suppressed: number
}

export const empty = (at: number): State => ({ windowStartedAt: at, lines: 0, first: "", counts: [], suppressed: 0 })

/** Adds one matching raw line to the window. */
export const push = (state: State, raw: string): State => {
  const key = signature(raw)
  const index = state.counts.findIndex((count) => count.signature === key)
  return {
    ...state,
    lines: state.lines + 1,
    first: state.lines === 0 ? raw : state.first,
    counts:
      index === -1
        ? [...state.counts, { signature: key, count: 1 }]
        : state.counts.map((count, at) => (at === index ? { ...count, count: count.count + 1 } : count)),
  }
}

/** Whether the window has matches and has been open long enough to flush. */
export const due = (state: State, now: number, windowMs: number) =>
  state.lines > 0 && now - state.windowStartedAt >= windowMs

export type Flush = {
  readonly state: State
  /** Present when the window was admitted: the rendered item text. */
  readonly item?: string
  /** Matching lines the admitted item carried. */
  readonly lines: number
  /** Matching lines this flush dropped over the minute budget. */
  readonly suppressed: number
}

/**
 * Closes the current window. With matches and room in the rolling minute budget
 * it renders one item; over budget it counts the window as suppressed and emits
 * nothing, so a chatty command cannot flood the Session.
 */
export const flush = (
  state: State,
  input: { readonly now: number; readonly windowMs: number; readonly used: number },
): Flush => {
  if (state.lines === 0) return { state: empty(input.now), lines: 0, suppressed: 0 }
  const carried = state.suppressed
  if (input.used >= LINES_PER_MINUTE)
    return {
      state: { ...empty(input.now), suppressed: carried + state.lines },
      lines: 0,
      suppressed: state.lines,
    }
  return {
    state: empty(input.now),
    item: render(state, { windowMs: input.windowMs, carried }),
    lines: state.lines,
    suppressed: 0,
  }
}

const render = (state: State, input: { readonly windowMs: number; readonly carried: number }) => {
  const shown = state.counts.slice(0, SIGNATURE_COUNT)
  const extra = state.counts.length - shown.length
  const signatures = shown.map((count) =>
    count.count > 1 ? `${count.signature || "(blank)"} ×${count.count}` : count.signature || "(blank)",
  )
  return [
    `${state.lines} matching line${state.lines === 1 ? "" : "s"} in ${seconds(input.windowMs)}s · first: ${limit(
      state.first,
    )}`,
    [...signatures, ...(extra > 0 ? [`+${extra} more signatures`] : [])].join(" · "),
    ...(input.carried > 0
      ? [`${input.carried} matching lines suppressed by the ${LINES_PER_MINUTE}/minute budget`]
      : []),
  ]
    .filter((line) => line.length > 0)
    .join("\n")
}

/** Renders a window duration without trailing zeros: 10s, 0.25s. */
export const seconds = (milliseconds: number) => {
  const value = milliseconds / 1_000
  const rounded = Math.round(value * 100) / 100
  return `${rounded}`
}
