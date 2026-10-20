/** Joins streamed body text. Tokens append; a longer chunk that starts with the current text is a snapshot and replaces it. */
export function joinStreamText(existing: string, incoming: string): string {
  if (!incoming) return existing
  if (!existing) return incoming
  if (incoming === existing) {
    // `\n` then `\n` is a Markdown paragraph break, not a snapshot of a
    // one-character message. Longer exact repeats are completed snapshots.
    return incoming.length <= 1 ? existing + incoming : existing
  }
  if (incoming.length > existing.length && incoming.startsWith(existing)) {
    return incoming
  }
  if (
    existing.length > incoming.length &&
    existing.startsWith(incoming) &&
    existing.slice(incoming.length).trim() === ""
  ) {
    return existing
  }
  return existing + incoming
}

/** Emits only what a completed snapshot adds after streamed tokens; a snapshot already contained in them emits nothing. */
export function snapshotRemainder(already: string, snapshot: string): string {
  if (!snapshot) return ""
  if (!already) return snapshot
  if (snapshot === already) return ""
  if (snapshot.startsWith(already)) return snapshot.slice(already.length)
  if (already.startsWith(snapshot)) return ""
  return snapshot
}

/** Body text from a stream. Whitespace is real content, not a missing field. */
export function streamTextDelta(value: unknown): string {
  return typeof value === "string" ? value : ""
}

/** @deprecated Use joinStreamText. Kept so existing imports keep working. */
export const mergeStream = joinStreamText
