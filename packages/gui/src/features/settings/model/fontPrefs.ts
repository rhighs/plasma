const FONTS_KEY = "supercode.fonts"

export const FONT_CHANGE_EVENT = "supercode:fontchange"

export type FontTarget = "ui" | "editor" | "terminal"

export type FontPref = { family: string; weight: number; size: number }

export type FontPrefs = Record<FontTarget, FontPref>

export const FONT_TARGETS: readonly FontTarget[] = ["ui", "editor", "terminal"]
export const FONT_WEIGHTS: readonly number[] = [300, 400, 500, 600, 700]
export const FONT_SIZE_MIN = 8
export const FONT_SIZE_MAX = 32
export const FONT_SIZE_DEFAULT = 13

export const FONT_PREFS_DEFAULT: FontPrefs = {
  ui: { family: "", weight: 400, size: FONT_SIZE_DEFAULT },
  editor: { family: "", weight: 400, size: FONT_SIZE_DEFAULT },
  terminal: { family: "", weight: 400, size: FONT_SIZE_DEFAULT },
}

const GENERICS = new Set(["serif", "sans-serif", "monospace", "system-ui", "ui-monospace", "ui-sans-serif", "ui-serif"])
const NAME = /^[\p{L}\p{N} ._+-]{1,64}$/u

const FALLBACK: Record<FontTarget, string> = {
  ui: "system-ui, sans-serif",
  editor: "ui-monospace, monospace",
  terminal: '"Symbols Nerd Font", "Symbols Nerd Font Mono", ui-monospace, monospace',
}

const VARS: Record<FontTarget, string> = {
  ui: "--font-sans",
  editor: "--font-mono",
  terminal: "--font-terminal",
}

export function parseFamilies(family: string): string[] {
  return family
    .split(",")
    .map((name) =>
      name
        .trim()
        .replace(/^(["'])(.*)\1$/, "$2")
        .trim(),
    )
    .filter((name) => GENERICS.has(name) || NAME.test(name))
}

function quoteFamilies(names: string[]) {
  return names.map((name) => (GENERICS.has(name) ? name : `"${name}"`)).join(", ")
}

export function fontStack(target: FontTarget, family: string): string | null {
  const names = parseFamilies(family)
  if (names.length === 0) return null
  return `${quoteFamilies(names)}, ${FALLBACK[target]}`
}

export function normalizeFontPref(raw: unknown, target: FontTarget): FontPref {
  const base = FONT_PREFS_DEFAULT[target]
  if (typeof raw !== "object" || raw === null) return base
  const val = raw as Partial<Record<keyof FontPref, unknown>>
  const family = typeof val.family === "string" ? parseFamilies(val.family).join(", ") : base.family
  const weight = FONT_WEIGHTS.find((w) => w === val.weight) ?? base.weight
  const size =
    typeof val.size === "number" && Number.isFinite(val.size)
      ? Math.round(Math.min(FONT_SIZE_MAX, Math.max(FONT_SIZE_MIN, val.size)))
      : base.size
  return { family, weight, size }
}

function normalizeFontPrefs(raw: Partial<Record<FontTarget, unknown>>): FontPrefs {
  return {
    ui: normalizeFontPref(raw.ui, "ui"),
    editor: normalizeFontPref(raw.editor, "editor"),
    terminal: normalizeFontPref(raw.terminal, "terminal"),
  }
}

export function loadFontPrefs(): FontPrefs {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(FONTS_KEY) ?? "null")
    return normalizeFontPrefs(typeof parsed === "object" && parsed !== null ? parsed : {})
  } catch {
    return FONT_PREFS_DEFAULT
  }
}

export function saveFontPrefs(prefs: FontPrefs): FontPrefs {
  const next = normalizeFontPrefs(prefs)
  try {
    if (JSON.stringify(next) === JSON.stringify(FONT_PREFS_DEFAULT)) localStorage.removeItem(FONTS_KEY)
    else localStorage.setItem(FONTS_KEY, JSON.stringify(next))
  } catch {
    // private mode / quota
  }
  return next
}

export function applyFontPrefs(prefs: FontPrefs) {
  const style = document.documentElement.style
  FONT_TARGETS.forEach((target) => {
    const stack = fontStack(target, prefs[target].family)
    if (stack) style.setProperty(VARS[target], stack)
    else style.removeProperty(VARS[target])
    style.setProperty(`--${target}-font-weight`, String(prefs[target].weight))
  })
  document.documentElement.classList.toggle("has-ui-font", fontStack("ui", prefs.ui.family) !== null)
  style.setProperty("--editor-font-size", `${prefs.editor.size}px`)
  style.setProperty("--terminal-font-size", String(prefs.terminal.size))
  window.dispatchEvent(new CustomEvent<FontPrefs>(FONT_CHANGE_EVENT, { detail: prefs }))
}

export function subscribeFontPrefs(onStoreChange: () => void) {
  window.addEventListener(FONT_CHANGE_EVENT, onStoreChange)
  return () => window.removeEventListener(FONT_CHANGE_EVENT, onStoreChange)
}

export function initFontPrefs() {
  applyFontPrefs(loadFontPrefs())
  window.addEventListener("storage", (e) => {
    if (e.key === null || e.key === FONTS_KEY) applyFontPrefs(loadFontPrefs())
  })
}

export type MeasureText = (family: string, text: string) => number

export function isProportional(family: string, measure: MeasureText): boolean {
  const names = parseFamilies(family)
  if (names.length === 0) return false
  const stack = quoteFamilies(names)
  return measure(stack, "iiiiiiiiii") !== measure(stack, "MMMMMMMMMM")
}

export function canvasMeasure(): MeasureText | null {
  const ctx = document.createElement("canvas").getContext("2d")
  if (!ctx) return null
  return (family, text) => {
    ctx.font = `16px ${family}, monospace`
    return ctx.measureText(text).width
  }
}

type LocalFontQuery = () => Promise<{ family: string }[]>

export function localFontQuery(): LocalFontQuery | null {
  const query = (window as { queryLocalFonts?: LocalFontQuery }).queryLocalFonts
  return typeof query === "function" ? query.bind(window) : null
}

export async function listSystemFonts(query: LocalFontQuery | null = localFontQuery()): Promise<string[] | null> {
  if (!query) return null
  try {
    const fonts = await query()
    return [...new Set(fonts.map((f) => f.family))].sort((a, b) => a.localeCompare(b))
  } catch {
    return null
  }
}
