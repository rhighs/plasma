import { afterEach, expect, test } from "bun:test"
import { RGBA } from "@opentui/core"
import { MarkdownToken, SyntaxToken, themeModes } from "@supercode/theme/tui"
import {
  BUILTIN_THEMES,
  DEFAULT_THEME,
  allThemes,
  builtinTheme,
  parseTheme,
  resolveThemeDocument,
  setCustomThemes,
} from "../../src/theme"
import { themeLabel, themeNames } from "../../src/component/settings/theme-row"
import { supercodeV2, v1Themes } from "../fixture/themes"

const min: Record<string, { text?: number; muted?: number; sel?: number }> = {
  brightened: { sel: 3.3 },
  "tokyo-night-day": { text: 4.5 },
  "one-dark": { text: 6.5 },
  "one-light": { sel: 3.8 },
  "solarized-dark": { text: 4.5, sel: 4.3 },
  "solarized-light": { text: 4, muted: 2.9 },
  "everforest-light": { text: 5 },
  "ayu-light": { text: 6, sel: 3.1 },
}
const names = BUILTIN_THEMES

afterEach(() => setCustomThemes({}))

test.each(names)("%s resolves every token to a color in exactly one mode", (name) => {
  const doc = builtinTheme(name)
  const modes = themeModes(doc)
  expect(modes.length).toBe(1)
  const theme = resolveThemeDocument(doc, modes[0])
  const leaves = colors({
    text: theme.text,
    background: theme.background,
    border: theme.border,
    scrollbar: theme.scrollbar,
    diff: theme.diff,
    syntax: theme.syntax,
    markdown: theme.markdown,
    dialog: theme.surface("dialog").background,
  })

  expect(leaves.length).toBeGreaterThan(80)
  leaves.forEach((val) => expect(val).toBeInstanceOf(RGBA))
  expect(Object.keys(theme.syntax).toSorted()).toEqual([...SyntaxToken.literals].toSorted())
  expect(Object.keys(theme.markdown).toSorted()).toEqual([...MarkdownToken.literals].toSorted())
  expect(theme.categorical.length).toBeGreaterThan(0)
})

test.each(names)("%s keeps diff and selection colors apart from the background", (name) => {
  const doc = builtinTheme(name)
  const theme = resolveThemeDocument(doc, themeModes(doc)[0])
  const bg = theme.background.base
  const sel = theme.background.action.primary.focused

  expect(theme.diff.background.added.equals(bg)).toBeFalse()
  expect(theme.diff.background.removed.equals(bg)).toBeFalse()
  expect(theme.diff.background.added.equals(theme.diff.background.removed)).toBeFalse()
  expect(sel.equals(bg)).toBeFalse()
  expect(sel.equals(theme.background.raised.base)).toBeFalse()
})

test.each(names)("%s meets text contrast on its background", (name) => {
  const doc = builtinTheme(name)
  const theme = resolveThemeDocument(doc, themeModes(doc)[0])
  const t = { text: 7, muted: 3, sel: 4.5, ...min[name] }

  expectContrast(theme.text.base, theme.background.base, t.text)
  expectContrast(theme.text.muted, theme.background.base, t.muted)
  expectContrast(theme.text.base, theme.background.raised.base, 3)
  expectContrast(theme.text.action.primary.focused, theme.background.action.primary.focused, t.sel)
})

test("darkened is the default theme", () => {
  expect(DEFAULT_THEME).toBe("darkened")
})

test("lists the built-ins plus discovered user themes", () => {
  expect(Object.keys(allThemes()).toSorted()).toEqual([...names].toSorted())

  setCustomThemes({ mine: v1Themes.dracula })
  expect(Object.keys(allThemes()).toSorted()).toEqual([...names, "mine"].toSorted())
})

test("the picker lists darkened and brightened first, then built-ins by label, then user themes", () => {
  setCustomThemes({ zeta: v1Themes.dracula, alpha: v1Themes.dracula })
  const list = themeNames(allThemes())
  const rest = list.slice(2, names.length).map(themeLabel)

  expect(list.slice(0, 2)).toEqual(["darkened", "brightened"])
  expect(rest).toEqual(rest.toSorted((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" })))
  expect(list.slice(names.length)).toEqual(["alpha", "zeta"])
  expect(themeLabel("catppuccin-frappe")).toBe("Catppuccin Frappé")
  expect(themeLabel("supercode-light")).toBe("Brightened")
})

test("a user theme named darkened overrides the built-in", () => {
  setCustomThemes({ darkened: supercodeV2 })

  expect(allThemes()["darkened"]).toBe(supercodeV2)
  expect(allThemes()["brightened"]).toBe(builtinTheme("brightened"))
})

test("user V1 theme files keep loading", () => {
  Object.entries(v1Themes).forEach(([name, src]) => {
    const doc = parseTheme(src, name)
    themeModes(doc).forEach((mode) => expect(resolveThemeDocument(doc, mode).text.base).toBeInstanceOf(RGBA))
  })
})

function colors(val: unknown): unknown[] {
  if (val instanceof RGBA) return [val]
  if (typeof val === "function") return []
  if (!val || typeof val !== "object") return [val]
  return Object.values(val).flatMap(colors)
}

function expectContrast(fg: RGBA, bg: RGBA, want: number) {
  expect(contrast(fg, bg)).toBeGreaterThanOrEqual(want)
}

function contrast(a: RGBA, b: RGBA) {
  const [x, y] = [luminance(a), luminance(b)].toSorted((p, q) => q - p)
  return (x! + 0.05) / (y! + 0.05)
}

function luminance(color: RGBA) {
  const [r, g, b] = color
    .toInts()
    .slice(0, 3)
    .map((v) => v / 255)
    .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
}
