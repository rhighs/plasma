import {
  migrateV1,
  parseThemeDocument,
  resolveThemeDocument,
  type ThemeDocument,
} from "@supercode/theme/tui"
import { resolveThemeColors } from "./resolve"
import type { Theme, ThemeV1Json } from "./v1"
import darkened from "./assets/darkened.json" with { type: "json" }
import brightened from "./assets/brightened.json" with { type: "json" }
import ayuDark from "./assets/ayu-dark.json" with { type: "json" }
import ayuLight from "./assets/ayu-light.json" with { type: "json" }
import ayuMirage from "./assets/ayu-mirage.json" with { type: "json" }
import catppuccinFrappe from "./assets/catppuccin-frappe.json" with { type: "json" }
import catppuccinLatte from "./assets/catppuccin-latte.json" with { type: "json" }
import catppuccinMacchiato from "./assets/catppuccin-macchiato.json" with { type: "json" }
import catppuccinMocha from "./assets/catppuccin-mocha.json" with { type: "json" }
import dracula from "./assets/dracula.json" with { type: "json" }
import everforestDark from "./assets/everforest-dark.json" with { type: "json" }
import everforestLight from "./assets/everforest-light.json" with { type: "json" }
import githubDark from "./assets/github-dark.json" with { type: "json" }
import githubLight from "./assets/github-light.json" with { type: "json" }
import gruvboxDark from "./assets/gruvbox-dark.json" with { type: "json" }
import gruvboxLight from "./assets/gruvbox-light.json" with { type: "json" }
import kanagawaWave from "./assets/kanagawa-wave.json" with { type: "json" }
import monokai from "./assets/monokai.json" with { type: "json" }
import nightOwl from "./assets/night-owl.json" with { type: "json" }
import nightfox from "./assets/nightfox.json" with { type: "json" }
import nord from "./assets/nord.json" with { type: "json" }
import oneDark from "./assets/one-dark.json" with { type: "json" }
import oneLight from "./assets/one-light.json" with { type: "json" }
import rosePine from "./assets/rose-pine.json" with { type: "json" }
import rosePineDawn from "./assets/rose-pine-dawn.json" with { type: "json" }
import rosePineMoon from "./assets/rose-pine-moon.json" with { type: "json" }
import solarizedDark from "./assets/solarized-dark.json" with { type: "json" }
import solarizedLight from "./assets/solarized-light.json" with { type: "json" }
import tokyoNight from "./assets/tokyo-night.json" with { type: "json" }
import tokyoNightDay from "./assets/tokyo-night-day.json" with { type: "json" }
import tokyoNightStorm from "./assets/tokyo-night-storm.json" with { type: "json" }

export { generateSyntax, selectedForeground, type Theme, type ThemeV1Json } from "./v1"
export { resolveThemeDocument, type ThemeDocument }

export type ThemeDocumentSource = Record<string, unknown>

const builtins = {
  darkened,
  brightened,
  "ayu-dark": ayuDark,
  "ayu-light": ayuLight,
  "ayu-mirage": ayuMirage,
  "catppuccin-frappe": catppuccinFrappe,
  "catppuccin-latte": catppuccinLatte,
  "catppuccin-macchiato": catppuccinMacchiato,
  "catppuccin-mocha": catppuccinMocha,
  dracula,
  "everforest-dark": everforestDark,
  "everforest-light": everforestLight,
  "github-dark": githubDark,
  "github-light": githubLight,
  "gruvbox-dark": gruvboxDark,
  "gruvbox-light": gruvboxLight,
  "kanagawa-wave": kanagawaWave,
  monokai,
  "night-owl": nightOwl,
  nightfox,
  nord,
  "one-dark": oneDark,
  "one-light": oneLight,
  "rose-pine": rosePine,
  "rose-pine-dawn": rosePineDawn,
  "rose-pine-moon": rosePineMoon,
  "solarized-dark": solarizedDark,
  "solarized-light": solarizedLight,
  "tokyo-night": tokyoNight,
  "tokyo-night-day": tokyoNightDay,
  "tokyo-night-storm": tokyoNightStorm,
}
export type BuiltinTheme = keyof typeof builtins
export const DEFAULT_THEME: BuiltinTheme = "darkened"
export const BUILTIN_THEMES = Object.keys(builtins) as BuiltinTheme[]

const legacy: Record<string, BuiltinTheme> = { "supercode-dark": "darkened", "supercode-light": "brightened" }

export function themeName(name: string, themes: Record<string, unknown> = allThemes()) {
  if (themes[name] !== undefined) return name
  return legacy[name] ?? name
}

const pluginThemes: Record<string, ThemeDocumentSource> = {}
let customThemes: Record<string, ThemeDocumentSource> = {}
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
  return {
    ...Object.fromEntries(BUILTIN_THEMES.map((name) => [name, builtinTheme(name)])),
    ...pluginThemes,
    ...customThemes,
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
