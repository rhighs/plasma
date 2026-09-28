import {
  migrateV1,
  parseThemeDocument,
  resolveThemeDocument,
  type ThemeDocument,
} from "@supercode/theme/tui"
import { resolveThemeColors } from "./resolve"
import type { Theme, ThemeV1Json } from "./v1"
import supercodeDark from "./assets/supercode-dark.json" with { type: "json" }
import supercodeLight from "./assets/supercode-light.json" with { type: "json" }

export { generateSyntax, selectedForeground, type Theme, type ThemeV1Json } from "./v1"
export { resolveThemeDocument, type ThemeDocument }

export type ThemeDocumentSource = Record<string, unknown>

const builtins = { "supercode-dark": supercodeDark, "supercode-light": supercodeLight }
export type BuiltinTheme = keyof typeof builtins
export const DEFAULT_THEME: BuiltinTheme = "supercode-dark"

const pluginThemes: Record<string, ThemeDocumentSource> = {}
let customThemes: Record<string, ThemeDocumentSource> = {}
let systemTheme: ThemeDocumentSource | undefined
const listeners = new Set<(themes: Record<string, ThemeDocumentSource>) => void>()
const parsed = new WeakMap<object, ThemeDocument>()
const builtinDocs = new Map<BuiltinTheme, ThemeDocument>()

export function builtinTheme(name: BuiltinTheme) {
  const cached = builtinDocs.get(name)
  if (cached) return cached
  const document = parseThemeDocument(builtins[name], name)
  builtinDocs.set(name, document)
  return document
}

function listThemes(): Record<string, ThemeDocumentSource> {
  // Priority: built-ins < plugin installs < custom files < generated system.
  const themes: Record<string, ThemeDocumentSource> = {
    "supercode-dark": builtinTheme("supercode-dark"),
    "supercode-light": builtinTheme("supercode-light"),
    ...pluginThemes,
    ...customThemes,
  }
  return {
    ...themes,
    system: systemTheme ?? themes.system ?? themes[DEFAULT_THEME],
  }
}

function syncThemes() {
  const themes = listThemes()
  for (const listener of listeners) listener(themes)
}

export function allThemes() {
  return listThemes()
}

export function isThemeSource(source: unknown): source is ThemeDocumentSource {
  if (typeof source !== "object" || source === null || Array.isArray(source)) return false
  return "theme" in source || "base" in source
}

export function parseTheme(source: ThemeDocumentSource, name = "theme") {
  const cached = parsed.get(source)
  if (cached) return cached

  const document = "theme" in source ? migrateV1(source as ThemeV1Json) : parseThemeDocument(source, name)

  parsed.set(source, document)
  return document
}

export function subscribeThemes(listener: (themes: Record<string, ThemeDocumentSource>) => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function setCustomThemes(themes: Record<string, unknown>) {
  customThemes = Object.fromEntries(
    Object.entries(themes).filter((entry): entry is [string, ThemeDocumentSource] => isThemeSource(entry[1])),
  )
  syncThemes()
}

export function setSystemTheme(theme: ThemeDocumentSource | undefined) {
  systemTheme = theme
  syncThemes()
}

export function hasTheme(name: string) {
  if (!name) return false
  return allThemes()[name] !== undefined
}

export function addTheme(name: string, theme: unknown) {
  if (!name) return false
  if (!isThemeSource(theme)) return false
  if (hasTheme(name)) return false
  pluginThemes[name] = theme
  syncThemes()
  return true
}

export function upsertTheme(name: string, theme: unknown) {
  if (!name) return false
  if (!isThemeSource(theme)) return false
  if (customThemes[name] !== undefined) {
    customThemes[name] = theme
  } else {
    pluginThemes[name] = theme
  }
  syncThemes()
  return true
}

export function resolveTheme(theme: ThemeV1Json, mode: "dark" | "light"): Theme {
  const resolved = resolveThemeColors(theme, mode)
  return {
    ...resolved.theme,
    _hasSelectedListItemText: resolved.hasSelectedListItemText,
    thinkingOpacity: resolved.thinkingOpacity,
  }
}
