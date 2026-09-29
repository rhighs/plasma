import type { CapturedFrame } from "@opentui/core"

const HIGHLIGHT = [
  [30, 42, 102],
  [228, 232, 255],
]

export function markSelected(frame: CapturedFrame) {
  return frame.lines
    .map((line) => {
      const text = line.spans.map((span) => span.text).join("")
      const idx = line.spans.findIndex(
        (span) =>
          HIGHLIGHT.some((rgb) => rgb.every((val, i) => val === span.bg.toInts()[i])) && span.text.startsWith("  "),
      )
      if (idx === -1) return text
      const col = line.spans.slice(0, idx).reduce((acc, span) => acc + span.text.length, 0)
      return text.slice(0, col) + "▸ " + text.slice(col + 2)
    })
    .join("\n")
}
