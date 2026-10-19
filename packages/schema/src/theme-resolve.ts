import type { Mode, ThemeDefinition, ThemeDocument } from "./theme.js"

export function mergeTheme(...values: unknown[]): Record<string, unknown> {
  return values.reduce<Record<string, unknown>>((result, value) => {
    if (!isRecord(value)) return result
    return Object.entries(value).reduce<Record<string, unknown>>((next, [key, item]) => {
      if (item === undefined) return next
      return {
        ...next,
        [key]: isRecord(item) ? mergeTheme(next[key], item) : item,
      }
    }, result)
  }, {})
}

export function selectThemeMode(document: ThemeDocument, mode: Mode = "light"): { theme: ThemeDefinition; mode: Mode } {
  const modes = themeModes(document)
  const selectedMode = modes.includes(mode) ? mode : modes[0]
  const selected = document[selectedMode]
  if (!selected) throw new Error("Theme must provide at least one mode")
  return { theme: mergeTheme(document.base, selected) as ThemeDefinition, mode: selectedMode }
}

export function themeModes(document: ThemeDocument): readonly Mode[] {
  return (["light", "dark"] as const).filter((mode) => document[mode] !== undefined)
}

export function supportsThemeMode(document: ThemeDocument, mode: Mode): boolean {
  return themeModes(document).includes(mode)
}

export function flattenTheme(document: ThemeDocument, mode: Mode): Record<string, string> {
  const source = selectThemeMode(document, mode).theme as unknown as Record<string, unknown>
  const out: Record<string, string> = {}
  walk(source, "", (path, val) => {
    if (path.startsWith("hue.") || path.startsWith("@dialog.") || path.startsWith("categorical.")) return
    out[path.replaceAll(".$", ".")] = resolveColor(source, val, [])
  })
  return out
}

export function themeIssues(colors: Record<string, string>): string[] {
  const pairs = [
    ["text.base", "background.base", 4.5],
    ["text.muted", "background.base", 3],
  ] as const
  return pairs.flatMap(([fg, bg, min]) => {
    const a = colors[fg]
    const b = colors[bg]
    if (!a || !b) return []
    const ratio = contrast(a, b)
    if (ratio === undefined || ratio >= min) return []
    return [`${fg} on ${bg} has contrast ${ratio.toFixed(2)}, below ${min}`]
  })
}

function contrast(a: string, b: string): number | undefined {
  const x = luminance(a)
  const y = luminance(b)
  if (x === undefined || y === undefined) return undefined
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}

function luminance(hex: string): number | undefined {
  const rgb = parseHex(hex)
  if (!rgb) return undefined
  const [r, g, b] = rgb.map((c) => {
    const s = c / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
}

function parseHex(hex: string): [number, number, number] | undefined {
  const m = /^#([\da-f]{3,8})$/i.exec(hex)
  if (!m?.[1]) return undefined
  const v = m[1].length <= 4 ? [...m[1]].map((c) => c + c).join("") : m[1]
  return [0, 2, 4].map((i) => Number.parseInt(v.slice(i, i + 2), 16)) as [number, number, number]
}

function resolveColor(source: Record<string, unknown>, val: string, stack: string[]): string {
  if (!val.startsWith("$")) return val
  const target = val.slice(1)
  if (stack.includes(target)) throw new Error(`Circular theme reference: ${[...stack, target].join(" -> ")}`)
  const hue = /^hue\.(.+)\.(\d+)$/.exec(target)
  const found = hue?.[1] && hue[2] ? readHue(source, hue[1], hue[2], []) : read(source, target)
  if (typeof found !== "string") throw new Error(`Theme reference "${val}" is not a color`)
  return resolveColor(source, found, [...stack, target])
}

function readHue(source: Record<string, unknown>, name: string, step: string, seen: string[]): unknown {
  if (seen.includes(name)) throw new Error(`Circular hue reference: ${[...seen, name].join(" -> ")}`)
  const scales = source["hue"]
  const scale = isRecord(scales) ? scales[name] : undefined
  if (typeof scale === "string") return readHue(source, scale.replace(/^\$hue\./, ""), step, [...seen, name])
  const color = isRecord(scale) ? scale[step] : undefined
  if (color === undefined) throw new Error(`Theme reference "$hue.${name}.${step}" was not found`)
  return color
}

function read(source: Record<string, unknown>, path: string): unknown {
  const found = path.split(".").reduce<unknown>((val, key) => (isRecord(val) ? val[key] : undefined), source)
  if (found === undefined) throw new Error(`Theme reference "$${path}" was not found`)
  return found
}

function walk(node: Record<string, unknown>, prefix: string, fn: (path: string, val: string) => void) {
  Object.entries(node).forEach(([key, val]) => {
    const path = prefix ? `${prefix}.${key}` : key
    if (typeof val === "string") return fn(path, val)
    if (isRecord(val)) walk(val, path, fn)
  })
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}
