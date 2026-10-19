export const ULTRACODE_KEYWORD = "ultracode"

export type UltracodeSpan = {
  readonly start: number
  readonly end: number
}

const WORD = /[\p{L}\p{N}_]/u
const CLOSERS: Record<string, string> = { "'": "'", '"': '"', "[": "]", "<": ">" }

export const ultracodeSpans = (text: string): UltracodeSpan[] => {
  if (!new RegExp(ULTRACODE_KEYWORD, "i").test(text)) return []
  if (text.startsWith("/")) return []

  const skipped: UltracodeSpan[] = []
  let opener: string | undefined
  let openedAt = 0
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]!
    if (opener !== undefined) {
      if (opener === "[" && ch === "[") {
        openedAt = i
        continue
      }
      if (ch !== CLOSERS[opener]) continue
      if (opener === "'" && WORD.test(text[i + 1] ?? "")) continue
      skipped.push({ start: openedAt, end: i + 1 })
      opener = undefined
      continue
    }
    const quoted = ch === "'" && !WORD.test(text[i - 1] ?? "")
    const tagged = ch === "<" && /[a-zA-Z/]/.test(text[i + 1] ?? "")
    if (quoted || tagged || (ch !== "<" && ch !== "'" && ch in CLOSERS)) {
      opener = ch
      openedAt = i
    }
  }

  return [...text.matchAll(new RegExp(`\\b${ULTRACODE_KEYWORD}\\b`, "gi"))].flatMap((m) => {
    const start = m.index
    const end = start + m[0].length
    if (skipped.some((r) => start >= r.start && start < r.end)) return []
    const before = text[start - 1]
    const after = text[end]
    if (before === "/" || before === "\\" || before === "-") return []
    if (after === "/" || after === "\\" || after === "-" || after === "?") return []
    if (after === "." && WORD.test(text[end + 1] ?? "")) return []
    return [{ start, end }]
  })
}

export const stripUltracode = (text: string): string => {
  const spans = ultracodeSpans(text)
  if (spans.length === 0) return text
  const kept = spans.reduce((acc, span) => ({ out: acc.out + text.slice(acc.cur, span.start), cur: span.end }), {
    out: "",
    cur: 0,
  })
  return (kept.out + text.slice(kept.cur))
    .replace(/[ \t]{2,}/g, " ")
    .replace(/^[ \t]+/, "")
    .replace(/[ \t]+$/, "")
}

export type UltracodeBadge = { text: string; tone: "activity" | "muted"; hint: "ignore" | "undo" }

export const ultracodeBadge = (opts: {
  text: string
  sessionOn: boolean
  ignored: boolean
}): UltracodeBadge | undefined => {
  if (opts.sessionOn) return undefined
  if (ultracodeSpans(opts.text).length === 0) return undefined
  return opts.ignored
    ? { text: "ultracode ignored", tone: "muted", hint: "undo" }
    : { text: "ultracode", tone: "activity", hint: "ignore" }
}

export const outgoingText = (text: string, ignored: boolean): string => (ignored ? stripUltracode(text) : text)

export type TextSegment = { text: string; hit: boolean }

export const ultracodeHighlight = (opts: { text: string; sessionOn: boolean; ignored: boolean }): UltracodeSpan[] =>
  opts.sessionOn || opts.ignored ? [] : ultracodeSpans(opts.text)

export const splitBySpans = (text: string, spans: readonly UltracodeSpan[]): TextSegment[] => {
  const out = spans.reduce<{ segs: TextSegment[]; cur: number }>(
    (acc, s) => ({
      segs: [
        ...acc.segs,
        ...(s.start > acc.cur ? [{ text: text.slice(acc.cur, s.start), hit: false }] : []),
        { text: text.slice(s.start, s.end), hit: true },
      ],
      cur: s.end,
    }),
    { segs: [], cur: 0 },
  )
  return out.cur < text.length ? [...out.segs, { text: text.slice(out.cur), hit: false }] : out.segs
}
