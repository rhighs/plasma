import type { ThemeEntry } from "@supercode/client"
import type { ColorScheme } from "./appearance"

const ID_KEY = "supercode.colorTheme"
const CACHE_KEY = "supercode.colorTheme.cache"

const VARS: Record<string, string> = {
  "background.base": "--color-background-base",
  "text.base": "--color-content",
  "background.action.primary.base": "--color-accent",
  "markdown.link": "--link-color",
  "markdown.heading": "--color-markdown-heading",
  "diff.highlight.added": "--color-diff-add",
  "diff.text.added": "--color-diff-add-fg",
  "diff.highlight.removed": "--color-diff-del",
  "diff.text.removed": "--color-diff-del-fg",
  "syntax.keyword": "--syntax-keyword",
  "syntax.function": "--syntax-function",
  "syntax.variable": "--syntax-variable",
  "syntax.string": "--syntax-string",
  "syntax.number": "--syntax-number",
  "syntax.type": "--syntax-type",
  "syntax.comment": "--syntax-comment",
  "syntax.punctuation": "--syntax-punctuation",
  "text.feedback.error.base": "--syntax-invalid",
}

const HEX = /^#(?:[\da-f]{3}|[\da-f]{4}|[\da-f]{6}|[\da-f]{8})$/i

let active: ThemeEntry | null = null
let committed: ThemeEntry | null = null

export function colorThemeVars(entry: ThemeEntry, scheme: ColorScheme): Record<string, string> {
  const colors = entry.colors[scheme]
  if (!colors) return {}
  return Object.fromEntries(
    Object.entries(VARS).flatMap(([token, name]) => {
      const val = colors[token]
      return val && HEX.test(val) ? [[name, val]] : []
    }),
  )
}

export function colorThemeScheme(entry: ThemeEntry | null, scheme: ColorScheme): ColorScheme {
  if (!entry || entry.modes.length === 0 || entry.modes.includes(scheme)) return scheme
  return entry.modes[0] ?? scheme
}

export function applyColorTheme(scheme: ColorScheme): ColorScheme {
  const style = document.documentElement.style
  Object.values(VARS).forEach((name) => style.removeProperty(name))
  const next = colorThemeScheme(active, scheme)
  if (active) Object.entries(colorThemeVars(active, next)).forEach(([name, val]) => style.setProperty(name, val))
  return next
}

export function loadColorThemeId(): string | null {
  try {
    return localStorage.getItem(ID_KEY)
  } catch {
    return null
  }
}

export function loadCachedColorTheme(): ThemeEntry | null {
  try {
    const raw = localStorage.getItem(CACHE_KEY)
    if (!raw) return null
    const val: unknown = JSON.parse(raw)
    return isEntry(val) ? val : null
  } catch {
    return null
  }
}

export function restoreColorTheme(entry: ThemeEntry | null) {
  active = entry
  committed = entry
}

export function previewColorTheme(entry: ThemeEntry | null) {
  active = entry
}

export function commitColorTheme(entry: ThemeEntry | null) {
  active = entry
  committed = entry
  try {
    if (!entry) {
      localStorage.removeItem(ID_KEY)
      localStorage.removeItem(CACHE_KEY)
      return
    }
    localStorage.setItem(ID_KEY, entry.id)
    localStorage.setItem(CACHE_KEY, JSON.stringify(entry))
  } catch {
    return
  }
}

export function committedColorTheme(): ThemeEntry | null {
  return committed
}

export function activeColorTheme(): ThemeEntry | null {
  return active
}

function isEntry(val: unknown): val is ThemeEntry {
  if (typeof val !== "object" || val === null) return false
  const rec = val as Record<string, unknown>
  return (
    typeof rec["id"] === "string" &&
    Array.isArray(rec["modes"]) &&
    typeof rec["colors"] === "object" &&
    rec["colors"] !== null
  )
}
