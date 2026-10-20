/** Whole-word, case-insensitive match outside quoted, bracketed, tagged and path-like text; slash commands are skipped. */
export const ULTRACODE_KEYWORD = "ultracode"

/** Number of rainbow steps used by the prompt glow; mirrors the theme scopes. */
export const ULTRACODE_GLOW_STEPS = 7

/** How often the glow's shimmer sweep advances, in milliseconds. */
export const ULTRACODE_GLOW_INTERVAL = 50

export type UltracodeSpan = {
  readonly start: number
  readonly end: number
}

type UltracodeGlow = {
  readonly start: number
  readonly end: number
  /** Index into the rainbow palette, by character position within the word. */
  readonly color: number
  /** True for the moving highlight (the current character and its neighbours). */
  readonly shimmer: boolean
}

const WORD = /[\p{L}\p{N}_]/u
const CLOSERS: Record<string, string> = { "'": "'", '"': '"', "[": "]", "<": ">" }

/** Finds every `ultracode` keyword span in a prompt. */
export function ultracodeSpans(text: string): UltracodeSpan[] {
  if (!new RegExp(ULTRACODE_KEYWORD, "i").test(text)) return []
  if (text.startsWith("/")) return []

  const skipped: UltracodeSpan[] = []
  let opener: string | undefined
  let openedAt = 0
  for (let index = 0; index < text.length; index++) {
    const char = text[index]!
    if (opener !== undefined) {
      if (opener === "[" && char === "[") {
        openedAt = index
        continue
      }
      if (char !== CLOSERS[opener]) continue
      if (opener === "'" && WORD.test(text[index + 1] ?? "")) continue
      skipped.push({ start: openedAt, end: index + 1 })
      opener = undefined
      continue
    }
    const quoted = char === "'" && !WORD.test(text[index - 1] ?? "")
    const tagged = char === "<" && /[a-zA-Z/]/.test(text[index + 1] ?? "")
    if (quoted || tagged || (char !== "<" && char !== "'" && char in CLOSERS)) {
      opener = char
      openedAt = index
    }
  }

  const spans: UltracodeSpan[] = []
  for (const match of text.matchAll(new RegExp(`\\b${ULTRACODE_KEYWORD}\\b`, "gi"))) {
    const start = match.index
    if (start === undefined) continue
    const end = start + match[0].length
    if (skipped.some((range) => start >= range.start && start < range.end)) continue
    const before = text[start - 1]
    const after = text[end]
    if (before === "/" || before === "\\" || before === "-") continue
    if (after === "/" || after === "\\" || after === "-" || after === "?") continue
    if (after === "." && WORD.test(text[end + 1] ?? "")) continue
    spans.push({ start, end })
  }
  return spans
}

/** The sweep starts ten characters before the first keyword and cycles over the span plus twenty. */
export function ultracodeGlow(spans: readonly UltracodeSpan[], tick: number): UltracodeGlow[] {
  if (spans.length === 0) return []
  const first = spans[0]!.start
  const last = spans[spans.length - 1]!.end
  const cycle = last - first + 20
  const glimmer = first - 10 + (((tick % cycle) + cycle) % cycle)
  const marks: UltracodeGlow[] = []
  for (const span of spans) {
    for (let index = span.start; index < span.end; index++) {
      marks.push({
        start: index,
        end: index + 1,
        color: (index - span.start) % ULTRACODE_GLOW_STEPS,
        shimmer: Math.abs(index - glimmer) <= 1,
      })
    }
  }
  return marks
}

/** Removes the keyword so the turn is sent without the orchestration trigger. */
export function stripUltracode(text: string): string {
  const spans = ultracodeSpans(text)
  if (spans.length === 0) return text
  let result = ""
  let cursor = 0
  for (const span of spans) {
    result += text.slice(cursor, span.start)
    cursor = span.end
  }
  result += text.slice(cursor)
  return result
    .replace(/[ \t]{2,}/g, " ")
    .replace(/^[ \t]+/, "")
    .replace(/[ \t]+$/, "")
}
