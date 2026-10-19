import { stringWidth } from "../../util/string-width"
import { formatCost } from "../progress/format"

export type PromptStatusTone = "base" | "muted" | "sep" | "activity" | "identity" | "success" | "warning" | "error"
export type PromptStatusSpan = { text: string; tone: PromptStatusTone; id?: string }

export type PromptStatusInput = {
  width: number
  model?: string
  provider?: string
  variant?: string
  ctx?: { tokens: number; percent?: number; window?: number }
  usage?: { input: number; output: number; cache?: number }
  cost?: number
  directory?: string
  branch?: string
  diff?: { additions: number; deletions: number }
  tps?: number
  agents?: number
  keyword?: { text: string; tone: PromptStatusTone; suffix?: string }
}

type Level = {
  tps: boolean
  cache: boolean
  diff: boolean
  cost: boolean
  usage: boolean
  bar: boolean
  keyword: boolean
  directory?: string
  place: boolean
}

const SEP: PromptStatusSpan = { text: " │ ", tone: "sep" }
const CELLS = 10

export function promptStatusText(spans: PromptStatusSpan[]) {
  return spans.map((span) => span.text).join("")
}

export function promptStatus(input: PromptStatusInput): PromptStatusSpan[] {
  const full: Level = {
    tps: true,
    cache: true,
    diff: true,
    cost: true,
    usage: true,
    bar: true,
    keyword: true,
    directory: input.directory,
    place: true,
  }
  const steps: Partial<Level>[] = [
    { tps: false },
    { cache: false },
    { diff: false },
    { cost: false },
    { usage: false },
    { bar: false },
    // The keyword hint is the last optional segment dropped; the context meter
    // bar goes just before it, and percent, warning and model always stay.
    { keyword: false },
  ]
  const levels = steps.reduce<Level[]>((acc, step) => [...acc, { ...acc[acc.length - 1]!, ...step }], [full])
  const hit = levels.map((level) => build(input, level)).find((spans) => fits(spans, input.width))
  if (hit) return hit
  const last = levels[levels.length - 1]!
  const room = input.width - width(build(input, { ...last, directory: "x" })) + 1
  const short = input.directory ? shorten(input.directory, room) : undefined
  if (short) return build(input, { ...last, directory: short })
  const bare = build(input, { ...last, directory: undefined })
  if (fits(bare, input.width)) return bare
  return build(input, { ...last, directory: undefined, place: false })
}

function build(input: PromptStatusInput, level: Level) {
  const segs: PromptStatusSpan[][] = []
  if (input.model)
    segs.push([
      { text: input.model, tone: "base" },
      ...(input.variant ? [{ text: ` ${input.variant}`, tone: "identity" as const }] : []),
      ...(input.provider ? [{ text: ` · ${input.provider}`, tone: "muted" as const }] : []),
    ])
  if (input.ctx) segs.push(ctx(input.ctx, level.bar))
  if (input.usage && level.usage)
    segs.push([
      { text: "↑", tone: "muted" },
      { text: compact(input.usage.input), tone: "base" },
      { text: " ↓", tone: "muted" },
      { text: compact(input.usage.output), tone: "base" },
      ...(level.cache && input.usage.cache !== undefined
        ? [
            { text: " ⟳", tone: "muted" as const },
            { text: `${input.usage.cache}%`, tone: "base" as const },
          ]
        : []),
    ])
  // A zero cost is either an unpriced provider or nothing spent yet; neither is worth a `$0.00`.
  if (formatCost(input.cost) && level.cost) segs.push([{ text: formatCost(input.cost), tone: "base" }])
  const place = [
    ...(level.directory ? [{ text: level.directory, tone: "muted" as const, id: "location" }] : []),
    ...(input.branch ? [{ text: input.branch, tone: "muted" as const }] : []),
  ].flatMap((span, idx) => (idx ? [{ text: " ", tone: "muted" as const }, span] : [span]))
  const diff = (
    input.diff && level.diff
      ? [
          ...(input.diff.additions ? [{ text: `+${input.diff.additions}`, tone: "success" as const }] : []),
          ...(input.diff.deletions ? [{ text: `-${input.diff.deletions}`, tone: "error" as const }] : []),
        ]
      : []
  ).flatMap((span, idx) => (idx ? [{ text: " ", tone: "muted" as const }, span] : [span]))
  if (level.place && (place.length || diff.length))
    segs.push([...place, ...(place.length && diff.length ? [{ text: " ", tone: "muted" as const }] : []), ...diff])
  if (input.tps && level.tps) segs.push([{ text: `${Math.round(input.tps)} tok/s`, tone: "base" }])
  if (input.agents)
    segs.push([{ text: `${input.agents} agent${input.agents === 1 ? "" : "s"}`, tone: "activity", id: "agents" }])
  if (input.keyword && level.keyword)
    segs.push([
      { text: input.keyword.text, tone: input.keyword.tone },
      ...(input.keyword.suffix ? [{ text: ` · ${input.keyword.suffix}`, tone: "muted" as const }] : []),
    ])
  return segs.flatMap((seg, idx) => (idx ? [SEP, ...seg] : seg))
}

function ctx(value: NonNullable<PromptStatusInput["ctx"]>, bar: boolean): PromptStatusSpan[] {
  if (value.percent === undefined)
    return [
      { text: "ctx ", tone: "muted" },
      { text: compact(value.tokens), tone: "base" },
    ]
  const tone: PromptStatusTone = value.percent >= 80 ? "warning" : "base"
  const filled = Math.max(0, Math.min(CELLS, Math.round(value.percent / CELLS)))
  return [
    { text: "ctx ", tone: "muted" },
    ...(tone === "warning" ? [{ text: "! ", tone }] : []),
    ...(bar
      ? [
          { text: "▰".repeat(filled), tone },
          { text: "▱".repeat(CELLS - filled) + " ", tone: "sep" as const },
        ]
      : []),
    { text: `${value.percent}%`, tone },
    ...(value.window ? [{ text: ` ${compact(value.tokens)}/${compact(value.window)}`, tone: "muted" as const }] : []),
  ]
}

function shorten(dir: string, room: number) {
  if (stringWidth(dir) <= room) return dir
  const parts = dir.split("/")
  return parts
    .map((_, idx) => `…/${parts.slice(idx + 1).join("/")}`)
    .find((val, idx) => idx < parts.length - 1 && stringWidth(val) <= room && val !== "…/")
}

function width(spans: PromptStatusSpan[]) {
  return stringWidth(promptStatusText(spans))
}

function fits(spans: PromptStatusSpan[], max: number) {
  return width(spans) <= max
}

export function compact(n: number) {
  if (n < 1000) return `${Math.round(n)}`
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 100_000 ? 1 : 0).replace(/\.0$/, "")}k`
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`
}
