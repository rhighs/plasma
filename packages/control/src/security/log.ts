export * as SecurityLog from "./log.js"

import { Cause, Effect, Formatter, Logger } from "effect"

// Fields print only when allowlisted: a log line is the cheapest place to leak relayed content.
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
      Object.entries(value).map(([entryKey, entry]) => [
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

// The one mutable seam: tests observe every line through a single sink. Passing nothing restores stdout.
export const setSink = (next?: (line: string) => void) => {
  sink = next ?? consoleSink
}

export const logger: Logger.Logger<unknown, void> = Logger.map(Logger.make(render), (line) => sink(line))

// For Bun callbacks with no ambient context; carries the redacting logger with the work.
export const runIsolated = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
  Effect.runPromise(effect.pipe(Effect.provide(Logger.layer([logger]))))
