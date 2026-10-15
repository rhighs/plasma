import { DateTime } from "effect"

const minute = 60_000
const hour = 60 * minute
const day = 24 * hour

/**
 * The wire carries epoch millis, but `DateTimeUtcFromMillis` decodes to Effect's
 * `DateTime.Utc`, so a value on its way to a formatter crosses back the way the
 * rest of the repository crosses it: `DateTime.toEpochMillis`.
 */
export function epochMillis(at: DateTime.Utc | undefined): number | undefined {
  return at === undefined ? undefined : DateTime.toEpochMillis(at)
}

/** An instant in the zone the wire uses, to the minute, with the zone stated. */
export function utcDateTime(at: DateTime.Utc): string {
  return `${new Date(DateTime.toEpochMillis(at)).toISOString().slice(0, 16).replace("T", " ")} UTC`
}

/**
 * How long ago something happened, in the plainest words that stay honest.
 *
 * Freshness is stated, never implied: a session list that says "8 days ago" for
 * a machine nobody has seen tells the user more than an empty list does, and an
 * offline state is never rendered as failure.
 */
export function relativeTime(at: number | undefined, now: number = Date.now()): string {
  if (at === undefined) return "never"
  const elapsed = now - at
  if (elapsed < minute) return "just now"
  if (elapsed < hour) return `${Math.floor(elapsed / minute)} min ago`
  if (elapsed < day) return `${Math.floor(elapsed / hour)} h ago`
  if (elapsed < 30 * day) return `${Math.floor(elapsed / day)} d ago`
  return new Date(at).toISOString().slice(0, 10)
}

/** A session's title, falling back to its id so a row is never blank. */
export function sessionTitle(session: { readonly title?: string; readonly session_id: string }): string {
  const title = session.title?.trim()
  return title === undefined || title === "" ? session.session_id : title
}
