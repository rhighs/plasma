import type { WidthMethod } from "@opentui/core"

export type SparklineRamp = "braille" | "block" | "ascii"
export type SparklineOverride = "auto" | SparklineRamp

export type SparklineOptions = {
  /** Width in terminal cells; values beyond it are dropped from the left. */
  width: number
  ramp: SparklineRamp
}

const BRAILLE_DOTS = [
  [6, 2, 1, 0],
  [7, 5, 4, 3],
] as const

// Cached glyph strings per height. Braille combines the two columns of a cell into one codepoint.
const BRAILLE_COLUMNS = BRAILLE_DOTS.map((dots) =>
  dots.reduce<number[]>((levels, dot) => [...levels, levels[levels.length - 1]! | (1 << dot)], [0]),
)
const BRAILLE_CELLS = BRAILLE_COLUMNS[0]!.flatMap((left) =>
  BRAILLE_COLUMNS[1]!.map((right) => String.fromCodePoint(0x2800 + left + right)),
)
const GLYPHS: Record<Exclude<SparklineRamp, "braille">, readonly string[]> = {
  block: [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"],
  ascii: [" ", "_", ".", "-", "=", "+", "*", "#", "@"],
}

/**
 * Braille needs a renderer that measures Unicode width and a font that draws braille. Terminals
 * that measure with wcwidth get ASCII, and `block` is the override for unicode terminals without
 * braille glyphs.
 */
export function resolveSparklineRamp(
  widthMethod: WidthMethod | undefined,
  override: SparklineOverride = "auto",
): SparklineRamp {
  if (override !== "auto") return override
  return widthMethod === "unicode" || widthMethod === "unicode-wide" ? "braille" : "ascii"
}

export function sparkline(values: readonly number[], options: SparklineOptions) {
  const width = Math.max(0, Math.floor(options.width))
  if (width === 0) return ""
  const first = values[0]
  if (first === undefined) return " ".repeat(width)
  const perCell = options.ramp === "braille" ? 2 : 1
  const min = Math.min(...values)
  const range = Math.max(...values) - min
  const points = [
    ...Array<number | undefined>(Math.max(0, width * perCell - values.length)).fill(first),
    ...values,
  ].slice(-width * perCell)
  if (options.ramp === "braille") {
    return Array.from({ length: width }, (_, cell) => {
      const left = points[cell * 2]
      const right = points[cell * 2 + 1]
      return BRAILLE_CELLS[(left === undefined ? 0 : height(left, min, range, 4)) * 5 + (right === undefined ? 0 : height(right, min, range, 4))]!
    }).join("")
  }
  const glyphs = GLYPHS[options.ramp]
  return Array.from(
    { length: width },
    (_, cell) => glyphs[height(points[cell]!, min, range, glyphs.length - 1)]!,
  ).join("")
}

function height(value: number, min: number, range: number, max: number) {
  if (range === 0) return 1
  return Math.max(1, Math.min(max, 1 + Math.round(((value - min) / range) * (max - 1))))
}
