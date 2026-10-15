export * as SecurityLog from "./log.js"

import { Cause, Effect, Formatter, Logger } from "effect"

/**
 * The control plane's structured logger.
 *
 * A trusted relay reads content in transit, so a log line is the cheapest
 * place to leak it permanently. Every structured field is therefore dropped
 * unless its key is on the allowlist below: "safe to print" is a decision
 * about the field, not a property of whoever passed it. Message strings are
 * code-authored and pass through, an `Error` is reduced to its name, and a
 * cause is summarised to its first line — anything else becomes
 * `"[redacted]"`, so a payload passed as a field can never reach stdout even
 * if a later code path forgets what it is holding.
 */
export const safeFields: ReadonlySet<string> = new Set([
  "machine",
  "session",
  "method",
  "why",
  "code",
  "bucket",
  "action",
  "target",
  "result",
  "kind",
  "status",
  "revision",
  "attempt",
  "count",
  "version",
])

const redacted = "[redacted]"
const maxDepth = 6

/** The value a field may print, or `redacted` when its key is not allowlisted. */
export const redact = (value: unknown, key: string | undefined, depth = 0): unknown => {
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean" || value == null)
    return key === undefined || safeFields.has(key) ? value : redacted
  if (depth >= maxDepth) return "[truncated]"
  if (Array.isArray(value)) return value.map((entry) => redact(entry, key, depth + 1))
  if (value instanceof Error) return key === undefined || safeFields.has(key) ? value.name : redacted
  if (typeof value === "object")
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>).map(([entryKey, entry]) => [
        entryKey,
        safeFields.has(entryKey) ? redact(entry, entryKey, depth + 1) : redacted,
      ]),
    )
  // Functions, symbols and bigints are not renderable facts.
  return redacted
}

/**
 * Log arguments are always an array at runtime, but a logger is typed for any
 * message; normalise rather than making the renderer guess.
 */
const messageOf = (message: unknown): ReadonlyArray<unknown> => (Array.isArray(message) ? message : [message])

/** One line per event: JSON with the allowlisted fields only. */
export const render = (options: Logger.Options<unknown>): string =>
  Formatter.formatJson({
    time: options.date.toISOString(),
    level: options.logLevel,
    message: messageOf(options.message).map((entry) => redact(entry, undefined)),
    ...(options.cause.reasons.length === 0 ? {} : { cause: causeLine(options.cause) }),
  })

const causeLine = (cause: Cause.Cause<unknown>): string =>
  Cause.prettyErrors(cause)
    .map((error) => `${error.name}: ${error.message}`)
    .join("; ")
    .split("\n")[0]
    ?.slice(0, 300) ?? "unknown"

const consoleSink = (line: string) => console.log(line)

let sink: (line: string) => void = consoleSink

/**
 * Where rendered lines go. The one mutable seam in this module: the control
 * plane writes logs from Bun callbacks and socket handlers that run in their
 * own runtimes, so a test that wants to assert on every line the process would
 * print needs one sink to observe, not a different logger per runtime. Passing
 * nothing restores stdout.
 */
export const setSink = (next?: (line: string) => void) => {
  sink = next ?? consoleSink
}

export const logger: Logger.Logger<unknown, void> = Logger.map(Logger.make(render), (line) => sink(line))

/**
 * Runs work at a runtime boundary that has no ambient context — a Bun
 * websocket callback, say. The redacting logger travels with the work, so a
 * line written from one of those callbacks is the same shape as any other.
 */
export const runIsolated = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
  Effect.runPromise(effect.pipe(Effect.provide(Logger.layer([logger]))))
